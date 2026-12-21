//! Built-in sample project: starter databases, a linked script node, a band
//! set, a ready-made Panel page and simulated generator entries. The native
//! workspace uses this for File → Open sample project; tests use it as a
//! file-based project fixture.

use crate::app::{App, NodeRole};
use crate::bus::BusCommand;
use crate::sim::{SrcKind, ValueSrc};

/// Sample generator period; `ROXY_SAMPLE_CYCLE_US` can shorten it for stress
/// runs.
const SAMPLE_CYCLE_US: u64 = 50_000;

/// Sample curves: real DBC signals, driven by the generator's own value
/// sources. `color` indexes the palette; ranges stay inside the DBC
/// declarations so the encoder never clamps the shape.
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

fn seed_sample_entries(app: &mut App) {
    let bus_count = app.snap.channel_count;
    for ch in 0..bus_count {
        let nodes: Vec<String> = app
            .snap
            .channels
            .get(ch)
            .and_then(|c| c.dbc.as_ref())
            .map(|db| db.nodes.clone())
            .unwrap_or_default();
        for node in nodes {
            app.set_node_role(ch as u8, &node, NodeRole::Simulated);
        }
    }
    let cycle_us = std::env::var("ROXY_SAMPLE_CYCLE_US")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value >= 1_000)
        .unwrap_or(SAMPLE_CYCLE_US);
    let entries: Vec<(u8, u32)> = app
        .snap
        .tx
        .iter()
        .map(|entry| (entry.channel, entry.id))
        .collect();
    for (ch, id) in entries {
        app.send(BusCommand::SetEntryActive { ch, id, on: true });
        app.send(BusCommand::SetEntryCycle { ch, id, cycle_us });
    }
    for spec in &SAMPLE_SIGNALS {
        let mut src = ValueSrc::new(spec.name, spec.kind, spec.lo, spec.hi);
        src.period_us = spec.period_us;
        src.phase_us = spec.phase_us;
        src.redraw_us = spec.redraw_us;
        // Random wheels would otherwise share one sequence and overlap
        // exactly on the plot.
        src.seed ^= (spec.color as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        app.send(BusCommand::SetEntrySource {
            ch: spec.ch,
            id: spec.id,
            src,
        });
        app.subscribe(app.can_key(spec.ch, spec.id, false, spec.name.to_string()));
    }
}

pub(crate) const SAMPLE_PROJECT_FILE: &str = "roxy-can-sample.rxproj";
pub(crate) const SAMPLE_SCRIPT_BAND_SET: &str = "speed-bands";
pub(crate) const SAMPLE_SCRIPT: &str = r#"let ticks = 0;

on timer 200 {
    ticks = (ticks + 1) % 16;
    send(0x640, ticks, 0x5A);
}

on panel_action("Beacon") {
    send(0x640, 0xFF, 0xA5);
}
"#;

/// Writes the built-in starter databases next to a fresh project file, so
/// the sample behaves like any other file-based project. Picking a folder
/// that already holds this sample only opens it again.
pub(crate) fn write_sample_project(parent: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let dir = sample_project_dir(parent)?;
    let project_path = dir.join(SAMPLE_PROJECT_FILE);
    if project_path.exists() {
        return Ok(project_path);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("sample folder {}: {e}", dir.display()))?;
    let databases = dir.join("databases");
    std::fs::create_dir_all(&databases)
        .map_err(|e| format!("sample databases {}: {e}", databases.display()))?;
    let sample_dbc = databases.join("sample.dbc");
    let motbus_dbc = databases.join("motbus.dbc");
    std::fs::write(&sample_dbc, crate::sample_data::SAMPLE_DBC)
        .map_err(|e| format!("sample.dbc: {e}"))?;
    std::fs::write(&motbus_dbc, crate::sample_data::MOTBUS_DBC)
        .map_err(|e| format!("motbus.dbc: {e}"))?;

    let mut app = App::headless();
    replace_can_dbc(&mut app, 0, "builtin:sample.dbc", &sample_dbc);
    replace_can_dbc(&mut app, 1, "builtin:motbus.dbc", &motbus_dbc);
    seed_sample_entries(&mut app);
    seed_sample_script(&mut app, &dir.join("scripts"))?;
    seed_sample_band_set(&mut app);
    seed_sample_panel(&mut app);
    for spec in &SAMPLE_SIGNALS {
        let key = app.can_key(spec.ch, spec.id, false, spec.name.to_string());
        chart_select_key(&mut app, key);
    }
    if !app.save_project(Some(project_path.clone())) {
        return Err(app.status.clone());
    }
    Ok(project_path)
}

fn replace_can_dbc(app: &mut App, bus: u8, builtin: &str, path: &std::path::Path) {
    app.remove_can_dbc(bus, builtin);
    app.add_can_dbc(bus, &path.to_string_lossy());
}

fn chart_select_key(app: &mut App, key: crate::observe::SigKey) {
    if app.graphics.is_empty() {
        app.new_graphics_window();
    }
    app.set_win_signal(
        crate::workspace::PopupTarget::Graphics(0),
        key.clone(),
        true,
    );
    app.subscribe(key);
}

/// One linked script bound to an already-simulated sample node. The project
/// saves only the relative path; the source itself lives in the `.rxcan`.
fn seed_sample_script(app: &mut App, scripts: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(scripts).map_err(|error| format!("sample scripts: {error}"))?;
    let path = scripts.join("engine_beacon.rxcan");
    std::fs::write(&path, SAMPLE_SCRIPT)
        .map_err(|error| format!("engine_beacon.rxcan: {error}"))?;
    app.send(BusCommand::AddNode {
        name: "Engine Beacon".to_string(),
        channel: 0,
        attached: Some((0, "EngineECU".to_string())),
    });
    let id = app.snap.nodes.last().expect("the sample script node").id;
    app.send(BusCommand::SetNodeFile {
        id,
        path: path.to_string_lossy().into_owned(),
        file_source: SAMPLE_SCRIPT.to_string(),
    });
    app.send(BusCommand::SetNodeSource {
        id,
        source: SAMPLE_SCRIPT.to_string(),
    });
    Ok(())
}

fn seed_sample_band_set(app: &mut App) {
    app.band_sets.push(crate::band::BandSet {
        id: SAMPLE_SCRIPT_BAND_SET.to_string(),
        name: "Engine speed bands".to_string(),
        bands: vec![
            crate::band::Band {
                upper: Some(2_000.0),
                inclusive: false,
                text: "idle".to_string(),
                color: Some(1),
            },
            crate::band::Band {
                upper: Some(5_000.0),
                inclusive: false,
                text: "cruise".to_string(),
                color: Some(2),
            },
            crate::band::Band {
                upper: None,
                inclusive: false,
                text: "boost".to_string(),
                color: Some(3),
            },
        ],
    });
}

fn seed_sample_panel(app: &mut App) {
    let speed = app
        .can_key(0, 0x100, false, "EngineSpeed".to_string())
        .text();
    let vehicle = app
        .can_key(0, 0x200, false, "VehicleSpeed".to_string())
        .text();
    let brake = app
        .can_key(0, 0x320, false, "BrakePressure".to_string())
        .text();
    app.panel_pages = vec![serde_json::json!({
        "format": "roxy-can.panel-page",
        "version": 1,
        "page": {
            "name": "Overview",
            "width": 160,
            "height": 90,
            "widgets": [
                {
                    "kind": "value",
                    "label": "Engine speed",
                    "source": speed,
                    "digits": 0,
                    "labelSet": SAMPLE_SCRIPT_BAND_SET,
                    "x": 2, "y": 2, "w": 18, "h": 6
                },
                {
                    "kind": "bar",
                    "label": "Vehicle speed",
                    "source": vehicle,
                    "min": 0,
                    "max": 300,
                    "digits": 1,
                    "x": 24, "y": 2, "w": 20, "h": 7
                },
                {
                    "kind": "lamp",
                    "label": "Brake",
                    "source": brake,
                    "threshold": 20,
                    "color": 2,
                    "x": 2, "y": 10, "w": 14, "h": 4
                },
                {
                    "kind": "button",
                    "label": "Beacon",
                    "action": "script",
                    "script": "Beacon",
                    "x": 24, "y": 11, "w": 16, "h": 5
                }
            ]
        }
    })];
}

/// A dedicated `roxy-can-sample` folder under the chosen parent; an existing
/// sample is reused, while unrelated non-empty folders get the next suffix.
fn sample_project_dir(parent: &std::path::Path) -> Result<std::path::PathBuf, String> {
    for index in 0..100 {
        let dir = if index == 0 {
            parent.join("roxy-can-sample")
        } else {
            parent.join(format!("roxy-can-sample-{index}"))
        };
        if !dir.exists() {
            return Ok(dir);
        }
        if dir.join(SAMPLE_PROJECT_FILE).exists() {
            return Ok(dir);
        }
        let empty = std::fs::read_dir(&dir)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false);
        if empty {
            return Ok(dir);
        }
    }
    Err("no free roxy-can-sample folder name in the selected directory".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_project_is_file_based_and_reopenable() {
        let dir =
            std::env::temp_dir().join(format!("roxy_can_sample_project_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = write_sample_project(&dir).expect("sample project written");
        assert!(project.ends_with("roxy-can-sample/roxy-can-sample.rxproj"));
        let databases = project.parent().expect("project folder").join("databases");
        assert!(databases.join("sample.dbc").exists());
        assert!(databases.join("motbus.dbc").exists());
        let scripts = databases.parent().expect("project folder").join("scripts");
        assert!(scripts.join("engine_beacon.rxcan").exists());
        let json = std::fs::read_to_string(&project).expect("project json");
        let parsed: crate::model::ProjectV2 = serde_json::from_str(&json).expect("project parses");
        assert_eq!(
            parsed.settings.nodes.len(),
            1,
            "sample ships one script node"
        );
        let node = &parsed.settings.nodes[0];
        assert_eq!(
            std::path::Path::new(&node.path),
            std::path::Path::new("scripts/engine_beacon.rxcan")
        );
        assert_eq!(
            node.attached.as_ref().map(|(_, name)| name.as_str()),
            Some("EngineECU")
        );
        assert!(
            parsed
                .settings
                .band_sets
                .iter()
                .any(|set| set.id == SAMPLE_SCRIPT_BAND_SET),
            "sample ships a reusable band set"
        );
        assert_eq!(
            parsed.settings.panel_pages.len(),
            1,
            "sample ships one panel page"
        );
        let paths: Vec<&str> = parsed
            .clusters
            .iter()
            .flat_map(|cluster| cluster.sources.iter())
            .filter_map(|source| match source {
                crate::model::ClusterSource::Dbc { path } => Some(path.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            paths
                .iter()
                .any(|path| std::path::Path::new(path)
                    == std::path::Path::new("databases/sample.dbc")),
            "relative DBC path: {paths:?}"
        );
        assert!(
            paths
                .iter()
                .any(|path| std::path::Path::new(path)
                    == std::path::Path::new("databases/motbus.dbc")),
            "relative DBC path: {paths:?}"
        );
        assert!(
            paths
                .iter()
                .all(|path| !path.starts_with("builtin:")
                    && !std::path::Path::new(path).is_absolute()),
            "no internal or absolute source in the project"
        );

        let mut app = App::blank();
        app.open_project_path(&project);
        assert_eq!(app.snap.channel_count, 2);
        assert!(
            app.can_paths(0)
                .iter()
                .all(|path| !path.starts_with("builtin:")),
            "the loaded buses point at files"
        );
        assert_eq!(app.graphics[0].signals.len(), 8, "sample lanes carry over");
        assert_eq!(app.snap.nodes.len(), 1, "the linked script reopens");
        assert_eq!(app.snap.nodes[0].source, SAMPLE_SCRIPT);
        assert!(
            app.band_sets
                .iter()
                .any(|set| set.id == SAMPLE_SCRIPT_BAND_SET)
        );
        assert_eq!(app.panel_pages.len(), 1, "the panel page reopens");
        assert!(
            app.snap.tx.iter().any(|entry| entry.active),
            "generators stay armed for the Start button"
        );
        assert!(
            !app.snap.measuring,
            "opening the sample does not auto-start"
        );

        app.start_virtual();
        assert!(
            app.snap.nodes[0]
                .panel_actions
                .iter()
                .any(|name| name == "Beacon"),
            "the script's Panel action is declared once the node runs"
        );
        assert!(
            app.snap.nodes[0]
                .log
                .iter()
                .all(|line| !line.starts_with("[check]")),
            "the sample script has no assembly warnings"
        );
        for now in [
            50_000, 100_000, 150_000, 200_000, 250_000, 300_000, 350_000, 400_000,
        ] {
            app.advance_clock(now);
            app.tick(now);
        }
        assert!(!app.snap.trace.is_empty(), "the sample produces frames");

        let reopened = write_sample_project(&dir).expect("existing sample reopens");
        assert_eq!(reopened, project, "the same sample is reused");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
