//! The headless command line: replay a CAN log, simulate a project, run a
//! project's script assertions against a fixed log, dump statistics, or
//! syntax-check node scripts -- the same bus core the GUI drives,
//! hand-cranked against the wall clock on the manual drive.

use crate::app::App;

/// What the command line asks for.
#[derive(Debug)]
pub enum Cli {
    /// No headless flags: hand the session to the workspace window.
    Gui,
    /// Print this text and exit successfully.
    Help(String),
    /// Run a headless project simulation and/or log replay.
    Run(CliOpts),
    /// Compile node scripts and report; exit non-zero on any failure.
    CheckScripts(ScriptCheck),
    /// Transcode a log to ASC: `--convert <in> <out>`. A pure stream
    /// transform -- no bus, no clock, no window.
    Convert(String, String),
    /// List the Kvaser channels canlib sees: a quick way to check the
    /// driver and adapters before using the hardware link.
    KvaserProbe,
    /// List the Vector channels vxlapi sees with their bus types, and --
    /// when a FlexRay-capable channel is present -- open it RX-only and
    /// drain it briefly: the FR-2 field diagnostic. `fibex` names a
    /// cluster description to validate and configure the channel from
    /// instead of the zeroed probe config.
    VectorProbe { fibex: Option<String> },
    /// Open one Vector CAN channel with init access, transmit a few frames and
    /// report **every** event tag the driver hands back: what a bench says about
    /// a frame nobody acknowledged. `--vector-tx-probe <channel>`.
    VectorTxProbe { channel: i32 },
    /// Decode a log's signals through its description database(s) and write
    /// a CSV, with no window and no bus clock: `--export-csv <log> --out
    /// <csv> [--dbc <f> ...] [--fibex <f> ...]`. CAN signals decode through the
    /// DBC(s), FlexRay signals through the cluster description of the bus the
    /// row arrived on -- so a recording with two clusters takes two `--fibex`.
    Export(ExportOpts),
}

/// Inputs of the `--export-csv` signal dump: the log, the destination CSV,
/// the (repeatable) CAN DBCs, and the FlexRay cluster descriptions -- also
/// repeatable, in bus order.
#[derive(Debug)]
pub struct ExportOpts {
    pub input: String,
    pub out: String,
    pub dbcs: Vec<String>,
    /// One description per FlexRay cluster: the first names bus 0, the second
    /// bus 1, and so on. A real CANoe recording can hold two clusters (see
    /// `log::blf`'s `wClusterNo`), and the same slot number on the other one
    /// means something else entirely.
    pub fibex: Vec<String>,
}

/// Which source drives the bus during a headless run. The project is
/// orthogonal: it supplies definitions, scripts and observers to either
/// source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunSource {
    /// Project generators and script nodes drive the simulated bus.
    Virtual,
    /// One recording drives the bus; project scripts/tests still run.
    Replay,
}

impl RunSource {
    pub fn tag(self) -> &'static str {
        match self {
            RunSource::Virtual => "simulation",
            RunSource::Replay => "replay",
        }
    }
}

#[derive(Debug)]
pub struct CliOpts {
    /// The log to replay, when `--replay` was given. May be combined with a
    /// project to run its scripts and assertions against the fixed log.
    pub replay: Option<String>,
    /// The project to load, when `--project` was given. Alone it simulates the
    /// virtual bus; with `--replay` it supplies definitions/scripts/observers.
    pub project: Option<String>,
    /// Profile name under the project's `profiles/` directory, when
    /// `--profile` was given: role overrides layered on the project.
    pub profile: Option<String>,
    /// Replay playback rate; meaningful only with `--replay`.
    pub speed: f64,
    /// Replay in the core's Fast mode: drain the log for its own timestamps
    /// without wall pacing. Useful for deterministic regression.
    pub fast: bool,
    /// Wall-clock seconds to run before stopping. Required for a virtual
    /// simulation; optional with replay (defaults to the whole log).
    pub duration_s: Option<f64>,
    /// Write the message-statistics CSV here when the run ends.
    pub stats_csv: Option<String>,
    /// Collect `test()` assertions and fail the process on failures.
    pub test_report: bool,
    /// Write the test report as JSON here.
    pub test_json: Option<String>,
}

impl CliOpts {
    pub fn source(&self) -> RunSource {
        if self.replay.is_some() {
            RunSource::Replay
        } else {
            RunSource::Virtual
        }
    }
}

/// Collected `test()` / `expect_*` results of one headless run, shared by the
/// text report and `--test-json`.
struct TestReport {
    rows: Vec<serde_json::Value>,
    lines: Vec<String>,
    failed: usize,
}

impl TestReport {
    fn collect(app: &App) -> Self {
        let mut rows = Vec::new();
        let mut lines = Vec::new();
        let mut failed = 0usize;
        for node in app.snap.nodes.iter() {
            for test in &node.tests {
                if test.failures > 0 {
                    failed += 1;
                }
                let failure = test.failure.as_ref().map(|failure| {
                    serde_json::json!({
                        "kind": failure.kind,
                        "message": failure.message,
                        "expected": failure.expected.and_then(serde_json::Number::from_f64),
                        "actual": failure.actual.and_then(serde_json::Number::from_f64),
                        "tolerance": failure.tolerance.and_then(serde_json::Number::from_f64),
                    })
                });
                rows.push(serde_json::json!({
                    "node": node.name,
                    "file": node.file_path,
                    "name": test.name,
                    "passed": test.passed(),
                    "runs": test.runs,
                    "failures": test.failures,
                    "line": test.jump_line(),
                    "time_s": test.time_s,
                    "failure_line": test.failure_line,
                    "first_failure_time_s": test.first_failure_time_s,
                    "last_failure_time_s": test.last_failure_time_s,
                    "failure": failure,
                }));
                lines.push(format!(
                    "    {} / {}: {} run, {} failed\n",
                    node.name, test.name, test.runs, test.failures
                ));
                if test.failures > 0 {
                    lines.push(format!(
                        "      FAIL {} / {}: {}\n",
                        node.name,
                        test.name,
                        test.failure_summary()
                    ));
                }
            }
        }
        Self {
            rows,
            lines,
            failed,
        }
    }

    fn write_json(&self, path: &str, opts: &CliOpts, source: RunSource) -> Result<(), String> {
        if let Some(parent) = std::path::Path::new(path).parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|error| format!("{path}: {error}"))?;
        }
        let total = self.rows.len();
        let body = serde_json::json!({
            "project": opts.project,
            "replay": opts.replay,
            "source": source.tag(),
            "fast": opts.fast,
            "ok": self.failed == 0,
            "total": total,
            "passed": total - self.failed,
            "failed": self.failed,
            "tests": self.rows,
        });
        std::fs::write(path, serde_json::to_string_pretty(&body).unwrap())
            .map_err(|error| format!("{path}: {error}"))
    }

    fn append_text(&self, report: &mut String) {
        report.push_str(&format!(
            "  tests      : {} run, {} failed\n",
            self.rows.len(),
            self.failed
        ));
        for line in &self.lines {
            report.push_str(line);
        }
    }
}

/// Inputs of the `--check-script` headless gate: the scripts to check,
/// optionally the DBCs (repeatable, merged in order) to run the
/// database-backed assembly checks against, and optionally the DBC node
/// name the scripts act as -- which turns on the send-set and reverse
/// implementation checks.
#[derive(Debug, Default)]
pub struct ScriptCheck {
    pub scripts: Vec<String>,
    pub dbcs: Vec<String>,
    pub node: Option<String>,
}

pub fn usage() -> &'static str {
    "roxy-can -- CAN bus analysis

  roxy-can                       open the native canvat Standard workspace (default)
  roxy-can --native [--project <p>] [--replay <log>] [--profile <name>]
                                 native window loading a project or recording
  roxy-can --replay <log> ...    replay a CAN log without any window
  roxy-can --project <p> ...     simulate a saved project without any window
  roxy-can --project <p> --replay <log> --test ...
                                 replay a log through a project's scripts and
                                 assertions (headless regression)
  roxy-can --check-script <f>    compile node scripts, no window needed
                                 (repeat the flag for more files; non-zero
                                 exit when any script fails). With
                                 --dbc/--node the DBC-backed assembly
                                 checks (signal refs, send set vs the
                                 node's declarations, reverse check,
                                 set_sig ranges) run here too
  roxy-can --convert <in> <out>  transcode a log (.asc/.blf) to ASC
  roxy-can --kvaser-probe        list the Kvaser channels canlib sees
  roxy-can --vector-probe        list Vector channels with bus types; opens
                                 a FlexRay channel rx-only when present.
                                 With --fibex, validates the cluster
                                 description, configures the channel from
                                 it and dumps the first event's raw bytes
  roxy-can --vector-tx-probe <ch>  open that Vector CAN channel, send a few
                                 frames, and print every event tag the driver
                                 returns -- what an unacknowledged frame looks
                                 like on this hardware
  roxy-can --export-csv <log> --out <csv>
            [--dbc <f> ...] [--fibex <f>]
                                 decode the log's signals through its
                                 description file(s) and write a CSV
                                 (no window, no bus): CAN signals via the
                                 DBC(s), FlexRay signals via the FIBEX/ARXML;
                                 rows merged in log-time order

run options
  --replay <path>    log to replay (.asc, .blf, .pcap or .pcapng); may be
                     combined with --project so project scripts/tests run
                     against the fixed log instead of the virtual bus
  --project <path>   project (.rxproj) to load: definitions, scripts and
                     observers; alone it simulates the virtual bus
                     (needs --duration)
  --profile <name>   overlay profiles/<name>.toml from the project
                     directory onto the project's node roles (needs
                     --project); every unknown bus/node/role is an error
  --speed <n>        playback rate, 1.0 = real time (needs --replay, default 1.0)
  --fast             drain the log at full speed without wall pacing (needs
                     --replay; cannot combine with --speed)
  --duration <s>     stop after this many wall-clock seconds (required without
                     --replay; with --replay stops before the end of the log)
  --stats <path>     write the message-statistics CSV when the run ends
  --test              collect test() assertions from the project run (needs
                     --project)
  --test-json <path> write the test report JSON (requires --test)
  --dbc <path>       DBC for --check-script's assembly checks (repeatable,
                     merged in order, first library wins on clashes)
  --node <name>      the DBC node name the checked scripts act as; turns
                     on the send-set and reverse implementation checks
  --fibex <path>     FIBEX/ARXML cluster description. For --vector-probe it
                     configures every channel probed (the first one given).
                     For --export-csv it is repeatable, one FlexRay cluster
                     each: the first describes bus 0, the second bus 1, and a
                     recording holding two clusters needs two to decode fully
  --export-csv <log> decode <log>'s signals to CSV through --dbc/--fibex
  --out <path>       destination CSV for --export-csv
  -h, --help         this text"
}

pub fn parse_args(args: &[String]) -> Result<Cli, String> {
    if args.is_empty() {
        return Ok(Cli::Gui);
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(Cli::Help(usage().to_string()));
    }
    let mut replay = None;
    let mut project = None;
    let mut profile = None;
    let mut convert: Option<(String, String)> = None;
    let mut kvaser_probe = false;
    let mut vector_probe = false;
    let mut vector_tx_probe: Option<i32> = None;
    let mut fibex = Vec::new();
    let mut speed = 1.0f64;
    let mut speed_set = false;
    let mut fast = false;
    let mut duration_s = None;
    let mut stats_csv = None;
    let mut test_report = false;
    let mut test_json = None;
    let mut scripts = Vec::new();
    // `--dbc` feeds either --check-script's assembly checks or --export-csv's
    // CAN decode; collect it once and route it by which command was asked for.
    let mut dbcs = Vec::new();
    let mut script_check = ScriptCheck::default();
    let mut export_input: Option<String> = None;
    let mut out: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        // Reads the value after `flag`, refusing an empty or missing one.
        fn value(args: &[String], i: &mut usize, name: &str) -> Result<String, String> {
            *i += 1;
            args.get(*i)
                .filter(|s| !s.is_empty())
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        }
        match args[i].as_str() {
            "--replay" => replay = Some(value(args, &mut i, "--replay")?),
            "--project" => project = Some(value(args, &mut i, "--project")?),
            "--profile" => profile = Some(value(args, &mut i, "--profile")?),
            "--convert" => {
                let input = value(args, &mut i, "--convert input")?;
                let output = value(args, &mut i, "--convert output")?;
                convert = Some((input, output));
            }
            "--kvaser-probe" => kvaser_probe = true,
            "--vector-probe" => vector_probe = true,
            "--vector-tx-probe" => {
                let raw = value(args, &mut i, "--vector-tx-probe")?;
                vector_tx_probe = Some(raw.parse::<i32>().map_err(|_| {
                    format!("`--vector-tx-probe` wants a channel number, got `{raw}`")
                })?);
            }
            "--fibex" => fibex.push(value(args, &mut i, "--fibex")?),
            "--check-script" => scripts.push(value(args, &mut i, "--check-script")?),
            "--dbc" => dbcs.push(value(args, &mut i, "--dbc")?),
            "--node" => script_check.node = Some(value(args, &mut i, "--node")?),
            "--export-csv" => export_input = Some(value(args, &mut i, "--export-csv")?),
            "--out" => out = Some(value(args, &mut i, "--out")?),
            "--speed" => {
                let raw = value(args, &mut i, "--speed")?;
                speed = raw
                    .parse()
                    .map_err(|_| format!("--speed wants a number, got `{raw}`"))?;
                if !speed.is_finite() || speed <= 0.0 {
                    return Err("--speed must be a positive number".to_string());
                }
                speed_set = true;
            }
            "--fast" => fast = true,
            "--duration" => {
                let raw = value(args, &mut i, "--duration")?;
                let d: f64 = raw
                    .parse()
                    .map_err(|_| format!("--duration wants a number of seconds, got `{raw}`"))?;
                if !d.is_finite() || d <= 0.0 {
                    return Err("--duration must be a positive number of seconds".to_string());
                }
                duration_s = Some(d);
            }
            "--stats" => stats_csv = Some(value(args, &mut i, "--stats")?),
            "--test" => test_report = true,
            "--test-json" => test_json = Some(value(args, &mut i, "--test-json")?),
            other => return Err(format!("unknown flag `{other}`")),
        }
        i += 1;
    }
    if !scripts.is_empty() {
        if replay.is_some() || project.is_some() || fast {
            return Err(
                "`--check-script` runs headless on its own; drop `--replay`/`--project`/`--fast`"
                    .to_string(),
            );
        }
        script_check.scripts = scripts;
        script_check.dbcs = std::mem::take(&mut dbcs);
        return Ok(Cli::CheckScripts(script_check));
    }
    if let Some(input) = export_input {
        if replay.is_some()
            || project.is_some()
            || profile.is_some()
            || convert.is_some()
            || kvaser_probe
            || vector_probe
            || vector_tx_probe.is_some()
            || stats_csv.is_some()
            || speed != 1.0
            || fast
        {
            return Err(
                "`--export-csv` decodes a log on its own; drop the other run flags".to_string(),
            );
        }
        let Some(out) = out else {
            return Err("`--export-csv` needs `--out <file.csv>`".to_string());
        };
        if dbcs.is_empty() && fibex.is_empty() {
            return Err(
                "`--export-csv` needs a `--dbc` and/or `--fibex` signal definition".to_string(),
            );
        }
        return Ok(Cli::Export(ExportOpts {
            input,
            out,
            dbcs,
            fibex,
        }));
    }
    if out.is_some() {
        return Err("`--out` belongs to `--export-csv`".to_string());
    }
    if !dbcs.is_empty() || script_check.node.is_some() {
        return Err("`--dbc`/`--node` belong to `--check-script` or `--export-csv`".to_string());
    }
    if let Some((input, output)) = convert {
        if replay.is_some() || project.is_some() || profile.is_some() || fast {
            return Err(
                "`--convert` transcodes a log on its own; drop the other run flags".to_string(),
            );
        }
        if !output.to_ascii_lowercase().ends_with(".asc") {
            return Err("`--convert` writes ASC; the output must end in .asc".to_string());
        }
        return Ok(Cli::Convert(input, output));
    }
    if kvaser_probe {
        if replay.is_some() || project.is_some() || profile.is_some() || fast {
            return Err("`--kvaser-probe` runs on its own; drop the other run flags".to_string());
        }
        return Ok(Cli::KvaserProbe);
    }
    if let Some(channel) = vector_tx_probe {
        if replay.is_some() || project.is_some() || profile.is_some() || vector_probe || fast {
            return Err(
                "`--vector-tx-probe` runs on its own; drop the other run flags".to_string(),
            );
        }
        if channel < 0 {
            return Err("`--vector-tx-probe` wants a channel index of 0 or above".to_string());
        }
        return Ok(Cli::VectorTxProbe { channel });
    }
    if vector_probe {
        if replay.is_some() || project.is_some() || profile.is_some() || fast {
            return Err("`--vector-probe` runs on its own; drop the other run flags".to_string());
        }
        // The probe configures every channel it opens from one description, so
        // it takes the first; a multi-cluster probe is not what this diagnostic
        // does.
        return Ok(Cli::VectorProbe {
            fibex: fibex.into_iter().next(),
        });
    }
    if let Some(path) = fibex.first() {
        return Err(format!(
            "`--fibex` belongs to `--vector-probe` or `--export-csv`; got `{path}` alone"
        ));
    }
    if profile.is_some() && project.is_none() {
        return Err("`--profile` overlays a `--project`; give both".to_string());
    }
    if fast && speed_set {
        return Err("`--fast` and `--speed` cannot be combined".to_string());
    }
    if fast && replay.is_none() {
        return Err("`--fast` belongs to `--replay`; give both".to_string());
    }
    if speed_set && replay.is_none() {
        return Err("`--speed` belongs to `--replay`; give both".to_string());
    }
    if replay.is_none() && project.is_some() && duration_s.is_none() {
        return Err(
            "`--project` without `--replay` simulates until told to stop; `--duration` is required"
                .to_string(),
        );
    }
    if replay.is_none() && project.is_none() {
        return Err("`--replay <log>` or `--project <project>` is required".to_string());
    }
    if (test_report || test_json.is_some()) && project.is_none() {
        return Err("`--test` requires `--project`".to_string());
    }
    if test_json.is_some() && !test_report {
        return Err("`--test-json` requires `--test`".to_string());
    }
    Ok(Cli::Run(CliOpts {
        replay,
        project,
        profile,
        speed,
        fast,
        duration_s,
        stats_csv,
        test_report,
        test_json,
    }))
}

/// Runs a virtual simulation and/or a log replay on the manual drive against
/// the real wall clock: the same `advance_clock` + `tick` lap the GUI's frame
/// loop performs, at a 1 ms cadence. A late lap only batches frames (the
/// stream drains everything due before the new playhead), so sleep
/// granularity costs smoothness, never data.
///
/// Loading a project is independent of the traffic source: a project alone
/// simulates the virtual bus, `--replay` alone plays a log, and both together
/// run the project's definitions/scripts/assertions against the fixed log.
pub fn run(opts: &CliOpts) -> Result<String, String> {
    let mut app = App::headless();
    let source = opts.source();
    let replaying = source == RunSource::Replay;
    let mut profile_summary: Option<String> = None;
    if let Some(project) = &opts.project {
        app.open_project_path(std::path::Path::new(project));
        if app.project_path.as_deref() != Some(std::path::Path::new(project)) {
            return Err(app.status.clone());
        }
        // The profile overlays role declarations (and the hardware mapping)
        // on the freshly opened project. A refused profile aborts the run
        // before any traffic.
        if let Some(name) = &opts.profile {
            let dir = std::path::Path::new(project)
                .parent()
                .unwrap_or(std::path::Path::new("."));
            let summary = crate::profile::apply_profile(&mut app, dir, name)?;
            app.settle();
            profile_summary = Some(summary);
        }
    }
    match source {
        RunSource::Virtual => app.start_virtual(),
        RunSource::Replay => {
            let log = opts.replay.as_deref().expect("validated by source");
            app.load_log(log);
            // A failed load leaves `log_path` untouched and explains itself in
            // the status line.
            if app.log_path != log {
                return Err(app.status.clone());
            }
            // Set before `replay`, whose StartReplay carries the UI's speed.
            // (No --record by design: the core drops Record state on replay
            // starts, since recording a replay would only duplicate the log.)
            app.set_replay_speed(opts.speed);
            if opts.fast {
                app.set_replay_fast(true);
            }
            // The explicit CLI log is the whole playback queue; ignore any
            // queue saved in the project.
            app.clear_replay_queue()
                .map_err(|error| format!("replay queue failed: {error}"))?;
            app.add_to_replay_queue(log.to_string())
                .map_err(|error| format!("replay queue failed: {error}"))?;
            app.replay();
        }
    }

    let t0 = std::time::Instant::now();
    let mut saw_timeline = false;
    let mut reason = if replaying {
        "end of log"
    } else {
        "duration limit"
    };
    loop {
        let now = t0.elapsed().as_micros() as u64;
        app.advance_clock(now);
        app.tick(now);
        // The playhead advances with the wall clock even past the last
        // frame, so this fires for every log -- empty ones on the first lap.
        if replaying {
            match app.replay_position() {
                Some((pos, dur)) => {
                    saw_timeline = true;
                    if pos >= dur {
                        break;
                    }
                }
                None => {
                    if saw_timeline {
                        reason = "source stopped";
                        break;
                    }
                }
            }
        }
        if let Some(limit) = opts.duration_s
            && t0.elapsed().as_secs_f64() >= limit
        {
            reason = "duration limit";
            break;
        }
        // Sleep until the next scheduled bus event, the replay/limit stop,
        // or the --duration deadline instead of polling every millisecond.
        let wait_now = t0.elapsed().as_micros() as u64;
        let mut wake = app.next_deadline(wait_now);
        if let Some(limit) = opts.duration_s {
            let limit_us = (limit * 1e6) as u64;
            wake = Some(wake.map_or(limit_us, |at| at.min(limit_us)));
        }
        let wait = match wake {
            Some(at) => std::time::Duration::from_micros(at.saturating_sub(wait_now)),
            // No scheduled work and no duration limit: keep the historical
            // short nap so a stopped source is noticed promptly.
            None => std::time::Duration::from_millis(1),
        };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
    if replaying && !saw_timeline {
        return Err("the replay never produced a timeline (is the log empty?)".to_string());
    }
    app.stop();

    let test_report = opts.test_report.then(|| TestReport::collect(&app));
    if let (Some(tests), Some(path)) = (&test_report, &opts.test_json) {
        tests.write_json(path, opts, source)?;
    }

    if let Some(csv) = &opts.stats_csv {
        app.export_stats_csv(0, csv);
        if !app.status.starts_with("exported") {
            return Err(format!("stats export failed: {}", app.status));
        }
    }

    let mut report = if replaying {
        let (pos, dur) = app.replay_position().unwrap_or((0.0, 0.0));
        let mut text = format!("replay finished ({reason})\n");
        if let Some(project) = &opts.project {
            text.push_str(&format!("  project    : {project}\n"));
        }
        let speed_label = if opts.fast {
            "Fast".to_string()
        } else {
            format!("{}x", opts.speed)
        };
        text.push_str(&format!(
            "  log        : {}\n  frames     : {}\n  playhead   : {:.3} / {:.3} s at {speed_label}\n",
            opts.replay.as_deref().unwrap_or_default(),
            app.snap.frame_counter,
            pos.min(dur),
            dur,
        ));
        text
    } else {
        format!(
            "simulation finished ({reason})\n  project    : {}\n  frames     : {}\n  sim clock  : {:.3} s\n",
            opts.project.as_deref().unwrap_or_default(),
            app.snap.frame_counter,
            app.snap.sim_t_us as f64 / 1e6,
        )
    };
    if let Some(summary) = &profile_summary {
        report.push_str(&format!("  profile    : {summary}\n"));
    }
    report.push_str(&format!(
        "  wall time  : {:.3} s\n",
        t0.elapsed().as_secs_f64()
    ));
    if let Some(csv) = &opts.stats_csv {
        report.push_str(&format!("  stats csv  : {csv}\n"));
    }
    if let Some(tests) = &test_report {
        tests.append_text(&mut report);
        if tests.failed > 0 {
            return Err(report);
        }
    }
    Ok(report)
}

/// Transcodes any readable log (ASC or BLF) into ASC: a pure stream
/// transform with no bus, clock, or recorder involvement -- which is why
/// the old "replay drops recording state" blocker does not apply. Frames
/// cross with their own timestamps, classes, and payloads, and the file's
/// FlexRay rows cross with them, so a mixed log stays mixed.
pub fn convert_log(input: &str, output: &str) -> Result<String, String> {
    // Same-file conversion truncates the input while the stream may be
    // mmap-reading it -- refuse rather than corrupt.
    if std::fs::canonicalize(input).ok() == std::fs::canonicalize(output).ok()
        && std::fs::canonicalize(input).is_ok()
    {
        return Err("--convert: input and output are the same file".to_string());
    }
    let mut stream = crate::log::open_stream(std::path::Path::new(input))
        .map_err(|e| format!("log load failed: {e}"))?;
    let mut w =
        crate::log::AscWriter::new(output).map_err(|e| format!("open output failed: {e}"))?;
    let (mut n, mut fr_n): (u64, u64) = (0, 0);
    // Both sides are read in log order, so the earlier timestamp wins; that
    // is what keeps a CAN and a FlexRay write interleaved as the input had them.
    let mut buf = Vec::new();
    loop {
        let can_t = stream.peek_t();
        let fr_t = stream.peek_fr_t();
        match (can_t, fr_t) {
            (None, None) => break,
            (Some(t), fr) if fr.is_none_or(|f| t <= f) => {
                let Some(f) = stream.next_frame() else { break };
                w.write(&f).map_err(|e| format!("write failed: {e}"))?;
                n += 1;
            }
            (Some(t), _) | (None, Some(t)) => {
                buf.clear();
                // `t` is the row `peek_fr_t` promised, so this always drains
                // at least that one; equal timestamps go together.
                stream.poll_fr_rows(t, &mut buf);
                if buf.is_empty() {
                    break;
                }
                for r in &buf {
                    w.write_fr(r).map_err(|e| format!("write failed: {e}"))?;
                }
                fr_n += buf.len() as u64;
            }
        }
    }
    w.finish().map_err(|e| format!("close failed: {e}"))?;
    Ok(format!(
        "converted {n} frame(s) and {fr_n} FlexRay row(s)\n  input : {input}\n  output: {output}"
    ))
}

/// Merges the `--dbc` files in order into one symbol table (first library
/// wins on clashes), matching the GUI's multi-database load. `None` when no
/// path was given.
fn merge_dbc_files(paths: &[String]) -> Result<Option<crate::dbc::SymbolTable>, String> {
    let mut table: Option<crate::dbc::SymbolTable> = None;
    for path in paths {
        let text = crate::dbc::read_file(std::path::Path::new(path))
            .map_err(|e| format!("{path}: {e}"))?;
        let parsed = crate::dbc::load_dbc_str(&text).map_err(|e| format!("{path}: {e}"))?;
        match &mut table {
            Some(t) => crate::dbc::absorb(t, parsed),
            None => table = Some(parsed),
        }
    }
    Ok(table)
}

/// Quotes a CSV field only when it would otherwise need it (a comma, quote,
/// or line break), doubling embedded quotes per RFC 4180.
pub(crate) fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Decodes a log's signals through its description file(s) into a CSV, with
/// no bus, clock, or window: CAN signals through the merged DBC(s), FlexRay
/// signals through the cluster description of the bus the row arrived on. Both
/// kinds stream off the same `FrameStream` the replayer reads, emitted merged
/// in log-time order, one row per decoded signal. Frames whose message the
/// databases do not name contribute nothing -- the export is driven by the
/// definitions, exactly as requested.
pub fn export_signals_csv(opts: &ExportOpts) -> Result<String, String> {
    use std::io::Write;

    let dbc = merge_dbc_files(&opts.dbcs)?;
    // One description per FlexRay cluster, in the order given: the first
    // describes bus 0, the second bus 1. A recording can hold both, and a slot
    // number means something different in each cluster -- so the same
    // description passed twice decodes both clusters, while passing one leaves
    // the other's rows undecodable and reported as such.
    let mut fr_dbs: std::collections::BTreeMap<u8, crate::fr_db::FrDb> = Default::default();
    for path in &opts.fibex {
        // Chinese-locale FIBEX/ARXML exports are often ANSI (GBK); the
        // same tolerant read the DBC loader and the vector probe use.
        let bytes = std::fs::read(path).map_err(|e| format!("FIBEX read failed: {path}: {e}"))?;
        let text = crate::dbc::text_from_bytes(bytes);
        let db = crate::fr_db::FrDb::parse(&text).map_err(|e| format!("{path}: {e}"))?;
        fr_dbs.insert(fr_dbs.len().try_into().unwrap_or(u8::MAX), db);
    }
    if dbc.is_none() && fr_dbs.is_empty() {
        return Err("no usable signal definition loaded".to_string());
    }

    let mut stream = crate::log::open_stream(std::path::Path::new(&opts.input))
        .map_err(|e| format!("log load failed: {e}"))?;
    let file = std::fs::File::create(&opts.out).map_err(|e| format!("open output failed: {e}"))?;
    let mut w = std::io::BufWriter::new(file);
    let write_line = |w: &mut std::io::BufWriter<std::fs::File>, row: String| {
        writeln!(w, "{row}").map_err(|e| format!("write failed: {e}"))
    };
    write_line(
        &mut w,
        "time_us,bus,message,signal,value,raw,unit,label".to_string(),
    )?;

    let mut rows = 0u64;
    let mut can_frames = 0u64;
    let mut fr_frames = 0u64;
    // FlexRay rows no description could decode -- either their cluster got no
    // description at all or that description has no frame for the slot. On a
    // two-cluster log that is the whole other cluster, and the report has to
    // say so rather than let the frame count speak for itself.
    let mut fr_skipped = 0u64;
    let mut batch: Vec<crate::trace::FrRow> = Vec::new();
    let mut cache = ModelCache::default();

    loop {
        let can_head = stream.peek_t();
        // Hunt for FlexRay rows only when there is a description to decode
        // them with, so a CAN-only export never touches the FR queue.
        let fr_head = if !fr_dbs.is_empty() {
            stream.peek_fr_t()
        } else {
            None
        };
        match (can_head, fr_head) {
            (None, None) => break,
            (Some(_), None) => {
                let Some(f) = stream.next_frame() else { break };
                can_frames += 1;
                emit_can(&dbc, &mut cache, &f, &mut w, &write_line, &mut rows)?;
            }
            (None, Some(ft)) => {
                stream.poll_fr_rows(ft, &mut batch);
                emit_fr_batch(
                    &fr_dbs,
                    &mut cache,
                    &mut batch,
                    &mut w,
                    &write_line,
                    &mut rows,
                    &mut fr_frames,
                    &mut fr_skipped,
                )?;
            }
            (Some(ct), Some(ft)) => {
                if ct <= ft {
                    let Some(f) = stream.next_frame() else { break };
                    can_frames += 1;
                    emit_can(&dbc, &mut cache, &f, &mut w, &write_line, &mut rows)?;
                } else {
                    stream.poll_fr_rows(ft, &mut batch);
                    emit_fr_batch(
                        &fr_dbs,
                        &mut cache,
                        &mut batch,
                        &mut w,
                        &write_line,
                        &mut rows,
                        &mut fr_frames,
                        &mut fr_skipped,
                    )?;
                }
            }
        }
    }
    w.flush().map_err(|e| format!("flush failed: {e}"))?;
    let skipped = if fr_skipped == 0 {
        String::new()
    } else {
        format!(", {fr_skipped} of them with no frame in the description")
    };
    Ok(format!(
        "exported {rows} signal row(s) from {can_frames} CAN + {fr_frames} FlexRay frame(s){skipped}\n  log : {}\n  out : {}",
        opts.input, opts.out
    ))
}

type Model = (
    std::sync::Arc<crate::model::Comm>,
    std::sync::Arc<crate::model::PlanCache>,
);

/// Per-bus model plans for the export walk: the DBC/FIBEX tables are only
/// readers' input, and the CSV's values come from the same plans the GUI
/// decodes with.
#[derive(Default)]
struct ModelCache {
    can: std::collections::HashMap<u8, Model>,
    fr: std::collections::HashMap<u8, Model>,
}

fn can_model(cache: &mut ModelCache, db: &crate::dbc::SymbolTable, ch: u8) -> Model {
    cache
        .can
        .entry(ch)
        .or_insert_with(|| {
            let mut ids = crate::model::ElementIds::new();
            let outcome = crate::model::import_symbol_table(
                db,
                &format!("CAN{ch}"),
                crate::model::ClusterId(u32::from(ch) + 1),
                &crate::model::ClusterSource::Dbc {
                    path: String::new(),
                },
                &mut ids,
                500,
                2000,
            );
            let (plans, _) = crate::model::PlanCache::build(&outcome.comm, 1);
            (
                std::sync::Arc::new(outcome.comm),
                std::sync::Arc::new(plans),
            )
        })
        .clone()
}

fn can_signals(
    cache: &mut ModelCache,
    db: &crate::dbc::SymbolTable,
    f: &crate::can::frame::CanFrame,
) -> Vec<crate::dbc::DecodedSignal> {
    let (comm, plans) = can_model(cache, db, f.channel);
    let cluster = crate::model::ClusterId(u32::from(f.channel) + 1);
    let frame = comm.frames_in_cluster(cluster).find(|frame| {
        matches!(
            frame.address,
            crate::model::FrameAddress::Can {
                id,
                extended,
                ..
            } if id == f.id && extended == f.extended
        )
    });
    let Some(frame) = frame else {
        return Vec::new();
    };
    let Some(plan) = plans.get(frame.id) else {
        return Vec::new();
    };
    crate::model::decode_payload(&comm, plan, &f.data[..f.len as usize])
        .into_iter()
        .filter_map(|value| crate::bus::BusCore::model_signal_decoded(&comm, value))
        .collect()
}

fn fr_signals(
    cache: &mut ModelCache,
    db: &crate::fr_db::FrDb,
    bus: u8,
    frame_ix: usize,
    payload: &[u8],
) -> Vec<crate::dbc::DecodedSignal> {
    let model = cache.fr.entry(bus).or_insert_with(|| {
        let mut ids = crate::model::ElementIds::new();
        let outcome = crate::model::import_fr_db(
            db,
            &format!("FR{bus}"),
            crate::model::ClusterId(1000 + u32::from(bus)),
            &crate::model::ClusterSource::Manual,
            &mut ids,
        );
        let (plans, _) = crate::model::PlanCache::build(&outcome.comm, 1);
        (
            std::sync::Arc::new(outcome.comm),
            std::sync::Arc::new(plans),
        )
    });
    let Some(name) = db.frame_index(frame_ix).map(|frame| frame.name.clone()) else {
        return Vec::new();
    };
    let cluster = crate::model::ClusterId(1000 + u32::from(bus));
    let Some(frame) = model.0.frame_by_name(cluster, &name) else {
        return Vec::new();
    };
    let Some(plan) = model.1.get(frame.id) else {
        return Vec::new();
    };
    crate::model::decode_payload(&model.0, plan, payload)
        .into_iter()
        .filter_map(|value| crate::bus::BusCore::model_signal_decoded(&model.0, value))
        .collect()
}

/// Writes one CAN frame's decoded signals to CSV through the merged DBC and
/// counts the rows. A frame whose message the DBC does not name is consumed
/// silently -- there is nothing to decode it against.
fn emit_can(
    dbc: &Option<crate::dbc::SymbolTable>,
    cache: &mut ModelCache,
    f: &crate::can::frame::CanFrame,
    w: &mut std::io::BufWriter<std::fs::File>,
    write_line: &impl Fn(&mut std::io::BufWriter<std::fs::File>, String) -> Result<(), String>,
    rows: &mut u64,
) -> Result<(), String> {
    let Some(db) = dbc else {
        return Ok(());
    };
    let msg = db
        .message_name_of((f.id, f.extended))
        .map(str::to_string)
        .unwrap_or_else(|| format!("{:X}", f.id));
    for d in can_signals(cache, db, f) {
        *rows += 1;
        write_line(
            w,
            format!(
                "{},{},{},{},{},{},{},{}",
                f.t_us,
                csv_field(&format!("CAN{}", f.channel)),
                csv_field(&msg),
                csv_field(&d.name),
                crate::dbc::fmt_decoded(&d.type_tag, d.phys),
                d.raw,
                csv_field(&d.unit),
                csv_field(d.label.as_deref().unwrap_or("")),
            ),
        )?;
    }
    Ok(())
}

/// Writes one drained FlexRay batch to CSV through the cluster description of
/// the bus each row arrived on, and counts the rows. A row is skipped -- and
/// counted in `skipped` -- when its cluster has no description, or that
/// description resolves no frame for its slot: there is nothing to decode it
/// against, and a silent half export of a two-cluster log reads as a complete
/// one.
#[allow(clippy::too_many_arguments)]
fn emit_fr_batch(
    fr_dbs: &std::collections::BTreeMap<u8, crate::fr_db::FrDb>,
    cache: &mut ModelCache,
    batch: &mut Vec<crate::trace::FrRow>,
    w: &mut std::io::BufWriter<std::fs::File>,
    write_line: &impl Fn(&mut std::io::BufWriter<std::fs::File>, String) -> Result<(), String>,
    rows: &mut u64,
    fr_frames: &mut u64,
    skipped: &mut u64,
) -> Result<(), String> {
    for row in batch.drain(..) {
        *fr_frames += 1;
        let Some(db) = fr_dbs.get(&row.bus) else {
            *skipped += 1;
            continue;
        };
        let Some(frame_ix) = db.frame_ix_at(row.slot, row.cycle, row.ab) else {
            *skipped += 1;
            continue;
        };
        let Some(frame) = db.frame_index(frame_ix) else {
            *skipped += 1;
            continue;
        };
        let msg = if frame.name.is_empty() {
            format!("slot{}", row.slot)
        } else {
            frame.name.clone()
        };
        // Spelled the way the Trace window's Bus column spells it, so a CSV
        // row says which cluster it came from: slot numbers repeat across
        // clusters.
        let bus = format!(
            "FR{}{}",
            row.bus,
            match row.ab {
                0 => " A",
                1 => " B",
                _ => "",
            }
        );
        for d in fr_signals(cache, db, row.bus, frame_ix, &row.payload) {
            *rows += 1;
            write_line(
                w,
                format!(
                    "{},{},{},{},{},{},{},{}",
                    row.t_us,
                    csv_field(&bus),
                    csv_field(&msg),
                    csv_field(&d.name),
                    crate::dbc::fmt_decoded(&d.type_tag, d.phys),
                    d.raw,
                    csv_field(&d.unit),
                    csv_field(d.label.as_deref().unwrap_or("")),
                ),
            )?;
        }
    }
    batch.clear();
    Ok(())
}

/// Lists the Kvaser channels canlib discovers: index, name, and whether
/// the channel is the driver's virtual one. The quickest check that the
/// driver and adapters are usable before touching the hardware link.
pub fn kvaser_probe() -> Result<String, String> {
    match crate::hw::kvaser::enumerate() {
        Ok(channels) => {
            let mut s = format!("{} Kvaser channel(s):\n", channels.len());
            for c in &channels {
                s.push_str(&format!("  ch{}: {}\n", c.index, c.name));
            }
            Ok(s)
        }
        Err(e) => Err(e),
    }
}

/// Opens a FlexRay channel for the probe: the FIBEX config when one was
/// parsed, the zeroed probe config otherwise.
fn open_probe_channel(
    index: i32,
    cfg: Option<&crate::hw::vector::flexray::XLfrClusterConfig>,
) -> Result<crate::hw::vector::flexray::FlexRayChannel, String> {
    match cfg {
        Some(cfg) => crate::hw::vector::flexray::FlexRayChannel::open_rx(index, cfg),
        None => crate::hw::vector::flexray::FlexRayChannel::open_rx(
            index,
            &crate::hw::vector::flexray::XLfrClusterConfig::default(),
        ),
    }
}

/// Lists the Vector channels vxlapi discovers with their raw capability
/// bits, then honestly tests FlexRay support: portal devices (VN7640...)
/// mux protocols per connector and `xlGetDriverConfig`'s bits do not
/// always tell the truth, so every channel gets an RX-only open attempt.
/// Channels that open get their cluster config read and -- when they
/// look usable (FR bit reported or a valid cluster config) -- a
/// two-second drain with the first event's raw bytes dumped. `fibex`
/// parses and applies a cluster description first, so a real reception
/// setup can be pre-flighted.
pub fn vector_probe(fibex: Option<&str>) -> Result<String, String> {
    let channels = crate::hw::vector::enumerate()?;
    let mut s = format!("{} Vector channel(s):\n", channels.len());
    match crate::hw::vector::present_usb_pids() {
        Some(pids) => s.push_str(&format!("present Vector USB PIDs: {pids:04X?}\n")),
        None => s.push_str("present Vector USB PIDs: PnP query unavailable\n"),
    }
    for c in &channels {
        s.push_str(&format!(
            "  ch{}: {} [hw={} dev={} sn={} caps=0x{:08X} fd:{} bus=0x{:08X} can:{} flexray:{} on_bus:{} connected:0x{:X}]\n",
            c.index,
            c.name,
            c.hw_type,
            c.hw_index,
            c.serial_number,
            c.caps,
            c.supports_fd(),
            c.bus_caps,
            c.can,
            c.flexray,
            c.is_on_bus,
            c.connected_bus_type
        ));
    }
    // One description file configures every probed channel; parse it
    // once, up front, so a broken file refuses the whole probe before
    // any driver call -- and so a user can validate a description with
    // no FR hardware attached at all.
    let fibex_cfg = match fibex {
        Some(path) => {
            // AUTOSAR/FIBEX exports from Chinese-locale tooling are often
            // ANSI (GBK) rather than UTF-8; same tolerant read as DBCs.
            let bytes = std::fs::read(path).map_err(|e| format!("FIBEX read failed: {e}"))?;
            let text = crate::dbc::text_from_bytes(bytes);
            let db = crate::fr_db::FrDb::parse(&text)?;
            let p = &db.params;
            let slots: Vec<u32> = db.frames.iter().map(|f| f.triggering.slot_id).collect();
            s.push_str(&format!(
                "cluster description {path}:\n  baudrate={} kbit/s cycle={} ms macrotick={} µs staticSlots={} payloadStatic={} minislots={}\n  frames: {} (slots: {})\n",
                p.speed_kbps,
                p.cycle_time_ms,
                p.macrotick_duration_us,
                p.number_of_static_slots,
                p.payload_length_static,
                p.number_of_minislots,
                db.frames.len(),
                slots
                    .iter()
                    .take(8)
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
            Some(crate::hw::vector::flexray::config_from_db(p))
        }
        None => None,
    };

    // The open scan: every channel, RX-only, with the FIBEX config when
    // one was parsed (zeroed otherwise). A CAN-only channel fails its
    // open here; nothing is drained yet.
    s.push_str("FlexRay open scan (rx-only):\n");
    let mut usable: Vec<i32> = Vec::new();
    // Channels whose port *opened* but whose cluster configuration was refused:
    // that is where "no FlexRay licence" and "we asked for no rights" look
    // identical, so they get swept below.
    let mut refused: Vec<i32> = Vec::new();
    for c in &channels {
        match open_probe_channel(c.index, fibex_cfg.as_ref()) {
            Ok(ch) => {
                let cfg = ch.channel_config().ok();
                let valid = cfg.as_ref().is_some_and(|cfg| {
                    cfg.status & crate::hw::vector::flexray::FR_CHANNEL_CFG_STATUS_VALID_CLUSTER_CFG
                        != 0
                });
                let status_word = match &cfg {
                    Some(cfg) => format!(
                        "status=0x{:08X}{}",
                        cfg.status,
                        if valid { " VALID_CLUSTER_CFG" } else { "" }
                    ),
                    None => "config read failed".to_string(),
                };
                s.push_str(&format!("  ch{}: open OK, {status_word}\n", c.index));
                // Opening *is* the proof now: the port is only handed back
                // after `xlFrSetConfiguration` accepted the cluster. The status
                // word says whether the driver also sees a running network --
                // 0 with nothing plugged in is expected, not a refusal.
                usable.push(c.index);
            }
            Err(e) => {
                if e.contains("FlexRay cluster configuration rejected") {
                    refused.push(c.index);
                }
                s.push_str(&format!("  ch{}: {e}\n", c.index));
            }
        }
    }
    if !refused.is_empty() {
        let cfg = fibex_cfg.clone().unwrap_or_default();
        s.push_str(
            "FlexRay permission scan (request -> granted / configuration result, numbers are the driver's own):\n",
        );
        for index in refused {
            for request in [0u64, 1, 2, 3, 7, 1u64 << index] {
                s.push_str(
                    &crate::hw::vector::flexray::FlexRayChannel::access_probe_line(
                        index, &cfg, request,
                    ),
                );
            }
        }
    }
    if usable.is_empty() {
        s.push_str("no channel usable for FlexRay reception (open failed everywhere, or no valid cluster config)\n");
        if fibex_cfg.is_none() {
            s.push_str("hint: pass --fibex <cluster description> so the channels can be configured for reception\n");
        }
        return Ok(s);
    }

    // Drain the usable channels, at most four: a machine whose every
    // channel opens must not stall the probe for a minute.
    s.push_str("draining usable channel(s), 2 s each:\n");
    for index in usable.iter().take(4) {
        s.push_str(&format!("ch{index}:\n"));
        let Ok(mut ch) = open_probe_channel(*index, fibex_cfg.as_ref()) else {
            s.push_str("  reopened failed (it opened during the scan) -- skipped\n");
            continue;
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut frames = 0usize;
        // A live cluster delivers a frame per millisecond, so the report shows
        // the first few and counts the rest -- a probe that drowns the terminal
        // is not a diagnostic.
        let mut shown = 0usize;
        // And up to eight *distinct* event headers, deduplicated on the 40
        // bytes ahead of the payload: one event confirms the offsets already
        // known, a handful that differ from each other is what pins down the
        // ones that are not (the reception channel A/B above all).
        const KEEP_HEADERS: usize = 8;
        let mut seen: Vec<[u8; 40]> = Vec::new();
        while std::time::Instant::now() < deadline {
            match ch.try_read_with_raw() {
                Some((f, raw)) => {
                    frames += 1;
                    if shown < 10 {
                        shown += 1;
                        s.push_str(&format!(
                            "  frame slot={} cycle={} len={} crc=0x{:04X}\n",
                            f.slot,
                            f.cycle,
                            f.payload.len(),
                            f.header_crc
                        ));
                    }
                    if seen.len() < KEEP_HEADERS {
                        let head: [u8; 40] = raw[..40].try_into().expect("40 bytes");
                        if !seen.contains(&head) {
                            seen.push(head);
                            s.push_str(&format!(
                                "  event {} raw bytes 0..64 (known: size@0 tag@4 flags@32 headerCRC@34 slot@36 cycle@38 len@39 data@40):\n    {:02x?}\n    {:02x?}\n",
                                seen.len(),
                                &raw[..32],
                                &raw[32..],
                            ));
                        }
                    }
                }
                None => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        }
        s.push_str(&format!(
            "  drained {frames} frame(s), {shown} shown, {} distinct event header(s) dumped\n",
            seen.len()
        ));
    }
    Ok(s)
}

/// Compiles each node script and reports the outcome per file. A file that
/// fails to read or compile prints its error and makes the whole run fail,
/// so a CI job or a pre-save hook can refuse broken scripts. Success prints
/// one `ok` line per script plus the static facts (response mapping, send
/// / receive sets). With `--dbc`/`--node` the database-backed assembly
/// checks the GUI runs at node start execute here too, printed under the
/// script that raised them.
pub fn check_scripts(check: &ScriptCheck) -> Result<String, String> {
    // Merge `--dbc` files in order into one table, matching the GUI's
    // multi-database loading semantics (first library wins on clashes).
    let dbc = if check.dbcs.is_empty() {
        None
    } else {
        let mut table: Option<crate::dbc::SymbolTable> = None;
        for path in &check.dbcs {
            let text = crate::dbc::read_file(std::path::Path::new(path))
                .map_err(|e| format!("{path}: {e}"))?;
            let parsed = crate::dbc::load_dbc_str(&text).map_err(|e| format!("{path}: {e}"))?;
            match &mut table {
                Some(t) => crate::dbc::absorb(t, parsed),
                None => table = Some(parsed),
            }
        }
        table
    };
    let mut lines = Vec::new();
    let mut failed = false;
    for path in &check.scripts {
        match std::fs::read_to_string(path) {
            Ok(src) => match crate::script::compile(&src) {
                Ok(mut script) => {
                    if let Some(db) = &dbc {
                        crate::node::resolve_frame_send_refs(&mut script, db);
                    }
                    lines.push(format!(
                        "ok      {path} ({} handlers)",
                        script.handlers.len()
                    ));
                    // The static response mapping (R2): events → timers →
                    // replies, derived from the compiled script itself.
                    for row in script.response_map() {
                        if row.armed_by.is_empty() {
                            continue; // a timer nobody arms: not a response
                        }
                        let replies = row
                            .sends
                            .iter()
                            .map(|(id, ext)| format!("{id:#X}{}", if *ext { "x" } else { "" }))
                            .collect::<Vec<_>>()
                            .join(", ");
                        lines.push(format!(
                            "        response: {} arms \"{}\" -> sends {}",
                            row.armed_by.join(", "),
                            row.timer_label,
                            replies
                        ));
                    }
                    // R2 静态事实表：发送集与接收集一目了然。
                    let sends = script
                        .send_refs
                        .iter()
                        .map(|(_, id, ext)| format!("{id:#X}{}", if *ext { "x" } else { "" }))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let recvs = script
                        .recv_refs
                        .iter()
                        .map(|(id, ext)| format!("{id:#X}{}", if *ext { "x" } else { "" }))
                        .collect::<Vec<_>>()
                        .join(", ");
                    lines.push(format!(
                        "        sends: {}",
                        if sends.is_empty() {
                            "-".to_string()
                        } else {
                            sends
                        }
                    ));
                    lines.push(format!(
                        "        receives: {}",
                        if recvs.is_empty() {
                            "-".to_string()
                        } else {
                            recvs
                        }
                    ));
                    // The assembly checks, same code path as the GUI's
                    // node start: only exit-code-relevant failure is the
                    // compile above; [check]/[info] lines are the report.
                    if let Some(db) = &dbc {
                        for line in crate::node::dbc_checks(&script, db, check.node.as_deref()) {
                            lines.push(format!("        {line}"));
                        }
                    }
                }
                Err(e) => {
                    lines.push(format!("failed {path}\n  {e}"));
                    failed = true;
                }
            },
            Err(e) => {
                lines.push(format!("failed {path}\n  {e}"));
                failed = true;
            }
        }
    }
    let mut report = lines.join("\n");
    report.push('\n');
    if failed { Err(report) } else { Ok(report) }
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
