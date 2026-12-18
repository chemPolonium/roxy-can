
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE,
};
use axum::http::{HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rust_embed::RustEmbed;
use tokio::sync::Notify;
use serde::{Deserialize, Serialize};
use std::io::IsTerminal;

use crate::app::{App, Mode, NodeRole};
use crate::bus::{BusCommand, SubView};
use crate::can::frame::{CanFrame, Direction};
use crate::hw::HwDriver;
use crate::observe::SigKey;
use crate::sim::{SrcKind, ValueSrc};
use crate::trigger::{TriggerAction, TriggerCmd, TriggerCond, TriggerKind};

/// Shared exit request. The core thread sets it when the UI asks to quit;
/// the Tokio server waits on the notification alongside Ctrl+C so both paths
/// use the same graceful shutdown instead of killing the process.
#[derive(Clone)]
struct ShutdownSignal {
    requested: Arc<AtomicBool>,
    wake: Arc<Notify>,
}

impl Default for ShutdownSignal {
    fn default() -> Self {
        Self {
            requested: Arc::new(AtomicBool::new(false)),
            wake: Arc::new(Notify::new()),
        }
    }
}

impl ShutdownSignal {
    fn request(&self) {
        self.requested.store(true, Ordering::Release);
        self.wake.notify_one();
    }

    #[cfg(test)]
    fn requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }
}

const PORT: u16 = 2010;
const SERIES_POINTS: usize = 120;
/// Rows the web frontend keeps. This matches the source ring's 50k limit
/// and CANoe's ~100k default order of magnitude.
const TRACE_LOG_CAP: usize = 50_000;
/// Samples kept per plotted signal before thinning. This is a display
/// budget, not a duration cap: when it is exceeded the store keeps the
/// whole time span and drops every other point (min/max per bucket), so a
/// measurement that runs for hours still starts at its first sample.
const SIGNAL_CAP: usize = 72_000;
/// All plotted signals share this display budget. Without it, selecting
/// hundreds of lanes hands the browser tens of millions of point arrays in
/// one seed; the chart cannot draw more than the screen anyway, and the
/// visible-range query restores detail when the user zooms.
const SIGNAL_POINT_BUDGET: usize = 1_048_576;
const SIGNAL_MIN_CAP: usize = 256;
/// Above this many points across the selection, the first seed runs on a
/// worker thread so opening a long recording does not stall the core loop.
const SIGNAL_SEED_SYNC_POINTS: usize = 2_000_000;
/// Sample generator period; `ROXY_WEB_CYCLE_US` can shorten it for stress runs.
const SAMPLE_CYCLE_US: u64 = 50_000;
/// Browser uploads are buffered in memory before landing in the temp folder.
/// This covers DBC/ARXML/project files and ordinary logs; bigger recordings
/// still go through a typed host path.
const UPLOAD_LIMIT: usize = 256 * 1024 * 1024;

/// Sample curves: real DBC signals, driven by the generator's own value
/// sources. `color` indexes the frontend palette; ranges stay inside the
/// DBC declarations so the encoder never clamps the shape.
struct SignalSpec {
    ch: u8,
    id: u32,
    name: &'static str,
    color: usize,
    kind: SrcKind,
    lo: f64,
    hi: f64,
    period_us: u64,
    phase_us: u64,
    redraw_us: u64,
}

const SAMPLE_SIGNALS: [SignalSpec; 8] = [
    SignalSpec {
        ch: 0,
        id: 0x100,
        name: "EngineSpeed",
        color: 0,
        kind: SrcKind::Sine,
        lo: 800.0,
        hi: 7000.0,
        period_us: 5_000_000,
        phase_us: 0,
        redraw_us: 0,
    },
    SignalSpec {
        ch: 0,
        id: 0x100,
        name: "ThrottlePos",
        color: 1,
        kind: SrcKind::Triangle,
        lo: 0.0,
        hi: 100.0,
        period_us: 3_000_000,
        phase_us: 400_000,
        redraw_us: 0,
    },
    SignalSpec {
        ch: 0,
        id: 0x200,
        name: "VehicleSpeed",
        color: 2,
        kind: SrcKind::Triangle,
        lo: 0.0,
        hi: 220.0,
        period_us: 12_000_000,
        phase_us: 0,
        redraw_us: 0,
    },
    SignalSpec {
        ch: 0,
        id: 0x320,
        name: "BrakePressure",
        color: 3,
        kind: SrcKind::Sine,
        lo: 0.0,
        hi: 90.0,
        period_us: 7_000_000,
        phase_us: 500_000,
        redraw_us: 0,
    },
    SignalSpec {
        ch: 1,
        id: 0x64,
        name: "EngSpeed",
        color: 4,
        kind: SrcKind::Ramp,
        lo: 0.0,
        hi: 6000.0,
        period_us: 8_000_000,
        phase_us: 0,
        redraw_us: 0,
    },
    SignalSpec {
        ch: 1,
        id: 0xC9,
        name: "CarSpeed",
        color: 5,
        kind: SrcKind::Sine,
        lo: 0.0,
        hi: 260.0,
        period_us: 10_000_000,
        phase_us: 0,
        redraw_us: 0,
    },
    SignalSpec {
        ch: 1,
        id: 0xC8,
        name: "WheelSpeedFL",
        color: 6,
        kind: SrcKind::Random,
        lo: 0.0,
        hi: 1200.0,
        period_us: 1_000_000,
        phase_us: 0,
        redraw_us: 50_000,
    },
    SignalSpec {
        ch: 1,
        id: 0xC8,
        name: "WheelSpeedRR",
        color: 7,
        kind: SrcKind::Random,
        lo: 0.0,
        hi: 1200.0,
        period_us: 1_000_000,
        phase_us: 0,
        redraw_us: 50_000,
    },
];
const PUBLISH_EVERY: Duration = Duration::from_millis(100);
/// Fast replay turns the ring over much faster than a screen can show.
/// Converting the newest 50k frames to web DTOs ten times a second is pure
/// overhead during the drain; 4 Hz keeps the Trace view alive and still
/// catches up as soon as the run stops.
const FAST_TRACE_SYNC_EVERY: Duration = Duration::from_millis(250);
/// Rows per ring folded into the web Trace during a Fast replay. The full
/// ring is reseeded when Fast stops, so skipping intermediate rows here costs
/// nothing after the run and keeps the 4 Hz browser payload small while the
/// bulk drain is running.
const FAST_TRACE_ROWS: usize = 2_000;
/// How often Analyze progress is polled while a background scan is active.
const SCAN_POLL_US: u64 = 20_000;

/// Serve the web UI until the process is killed. `--port <n>` overrides the
/// default, `--web` itself is already consumed by the caller.
pub fn run(args: &[String], open: bool) -> Result<(), String> {
    let port = args
        .iter()
        .position(|arg| arg == "--port")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(PORT);
    let project = flag_value(args, "--project");
    let replay = flag_value(args, "--replay");
    let profile = flag_value(args, "--profile");
    if let Some(path) = &replay {
        println!("web session replay: {path}");
    } else if let Some(path) = &project {
        println!("web session project: {path}");
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let shutdown = ShutdownSignal::default();
    let shared = Arc::new(Mutex::new(Arc::new(PublishedState::new(
        Arc::new(WebState::default()),
        0,
        0,
        0,
        0,
        StaticFragments::default(),
    ))));
    let trace = Arc::new(Mutex::new(TraceStore::default()));
    let signals = Arc::new(Mutex::new(SignalStore::default()));
    let catalog = Arc::new(Mutex::new(WebCatalog::default()));
    let hardware = Arc::new(Mutex::new(HardwareCache::default()));
    let scripts = Arc::new(Mutex::new(Vec::new()));
    let visibility = Arc::new(PanelVisibility::default());
    {
        let shutdown = shutdown.clone();
        let shared = shared.clone();
        let trace = trace.clone();
        let signals = signals.clone();
        let catalog = catalog.clone();
        let scripts = scripts.clone();
        let visibility = visibility.clone();
        std::thread::Builder::new()
            .name("roxy-web-core".to_string())
            .spawn(move || {
                app_loop(
                    rx,
                    SharedStores {
                        shared,
                        trace,
                        signals,
                        catalog,
                        scripts,
                        visibility,
                    },
                    project,
                    replay,
                    profile,
                    shutdown,
                )
            })
            .map_err(|error| format!("Could not start the core thread: {error}"))?;
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("Could not start the async runtime: {error}"))?;
    runtime.block_on(async move {
        let api = Router::new()
            .route("/state", get(state))
            .route("/catalog", get(catalog_handler))
            .route("/hardware", get(hardware_handler))
            .route("/fs/list", get(fs_list_handler))
            .route("/fs/mkdir", post(create_folder_handler))
            .route("/fs/rename", post(rename_folder_handler))
            .route("/fs/delete", post(delete_folder_handler))
            .route("/nodes", get(scripts_handler))
            .route("/script-help", get(script_help_handler))
            .route(
                "/debug",
                get(debug_view_handler).post(debug_command_handler),
            )
            .route("/command", post(command))
            .route("/signal-range", post(signal_range_handler))
            .route(
                "/upload",
                post(upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
            )
            .route("/download", get(download).delete(discard_download))
            .route("/recording", get(recording_download))
            .with_state(ApiState {
                shared,
                trace,
                signals,
                catalog,
                hardware,
                scripts,
                visibility,
                host: tx,
            });
        let app = Router::new().nest("/api", api).fallback(static_file);
        let http_shutdown = shutdown.clone();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::AddrInUse {
                    format!(
                        "Could not listen on 127.0.0.1:{port}: the port is already in use. \
                         Close the other program or pass --port <n>."
                    )
                } else {
                    format!("Could not listen on 127.0.0.1:{port}: {error}")
                }
            })?;
        let url = format!("http://127.0.0.1:{port}");
        println!("roxy-can {} is serving on {url}", env!("CARGO_PKG_VERSION"));
        let interactive = std::io::stdout().is_terminal();
        let elevated = process_is_elevated();
        if should_open_browser(open, elevated, interactive) {
            println!("Opening the roxy-can web UI in your default browser…");
            match open_browser(&url) {
                Ok(()) => println!("If it did not open, visit {url}. Press Ctrl+C to stop."),
                Err(error) => println!(
                    "Could not launch the browser ({error}). Open {url} yourself. \
                     Press Ctrl+C to stop."
                ),
            }
        } else if open {
            // Opening a browser is only safe from an ordinary interactive
            // console. An elevated process starts an elevated browser, and a
            // captured or sandboxed console (an agent run, `cargo run > log`)
            // breaks the browser's single-instance hand-off; both end in the
            // browser's "running elevated" prompt, so those runs print the
            // address instead.
            if elevated {
                println!(
                    "Running elevated: the browser is not opened automatically \
                     (it would start with administrator rights)."
                );
            } else {
                println!(
                    "Running without an interactive console: the browser is not \
                     opened automatically."
                );
            }
            println!("Open {url} in your browser. Press Ctrl+C to stop.");
        } else {
            println!("Open {url} in your browser. Press Ctrl+C to stop.");
        }
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = http_shutdown.wake.notified() => {}
                }
            })
            .await
            .map_err(|error| format!("HTTP server stopped: {error}"))
    })
}

