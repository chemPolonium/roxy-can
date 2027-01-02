//! Built-in sample project: a simulated car-light ECU script, a small set of
//! generated background signals, a focused Panel page for switching the
//! lights, and a Calibration (CCP) VALUE definition for the blink interval.
//! The native workspace uses this for File → Open sample project; tests use
//! it as a file-based project fixture.

use crate::app::{App, NodeRole};
use crate::bus::BusCommand;
use crate::sim::{SrcKind, ValueSrc};

/// Sample generator period; `ROXY_SAMPLE_CYCLE_US` can shorten it for stress
/// runs.
const SAMPLE_CYCLE_US: u64 = 50_000;

/// Minimal background traffic: three signals are enough to keep Trace and
/// Graphic alive while the car-light ECU and Calibration panel carry the demo.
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

const SAMPLE_SIGNALS: [SignalSpec; 3] = [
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
];

const SAMPLE_ACTIVE_ENTRIES: [(u8, u32); 2] = [(0, 0x100), (0, 0x200)];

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
        let on = SAMPLE_ACTIVE_ENTRIES.contains(&(ch, id));
        app.send(BusCommand::SetEntryActive { ch, id, on });
        if on {
            app.send(BusCommand::SetEntryCycle { ch, id, cycle_us });
        }
    }
    for spec in &SAMPLE_SIGNALS {
        let mut src = ValueSrc::new(spec.name, spec.kind, spec.lo, spec.hi);
        src.period_us = spec.period_us;
        src.phase_us = spec.phase_us;
        src.redraw_us = spec.redraw_us;
        // Give each curve its own color without changing the shared shape.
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
pub(crate) const SAMPLE_SCRIPT: &str = r#"// 车灯 ECU 示例：面板按钮发送 0x501 切换车灯，脚本控制闪烁并广播 0x502。
// 同时作为最小 CCP 2.1 从站，供 Calibration 面板标定闪烁间隔：
//   CCP 内存 0x2000..0x20FF -> mem[0..255]；0x2000 为 FlashInterval（U16 LE，毫秒）
let mem = bytes(256);
let mta = 0x2000;
let connected = false;
let lights_on = 0;
let blink_level = 0;
let last_toggle = 0.0;
let status_sent = false;

on start {
    mem[0] = 0xF4;              // 默认闪烁间隔 500 ms
    mem[1] = 0x01;
    mta = 0x2000;
    connected = false;
    lights_on = 0;
    blink_level = 0;
    last_toggle = 0.0;
    status_sent = false;
}

// 面板按钮发送 LightSwitch (0x501)；每次按下切换车灯开/关。
on message 0x501 {
    if (frame_byte(0) == 1) {
        if (lights_on != 0) {
            lights_on = 0;
            blink_level = 0;
        } else {
            lights_on = 1;
            blink_level = 1;
            last_toggle = now();
        }
        send(0x502, blink_level * 3);
    }
}

// 10 ms 节拍：按标定间隔（mem[0..1]）翻转左右灯状态。
on timer 10 {
    if (!status_sent) {
        status_sent = true;
        send(0x502, blink_level * 3);
    }
    if (lights_on != 0) {
        let interval_ms = mem[0] + mem[1] * 256;
        if (interval_ms < 50) {
            interval_ms = 50;
        }
        if (now() - last_toggle >= interval_ms / 1000.0) {
            blink_level = 1 - blink_level;
            last_toggle = now();
            send(0x502, blink_level * 3);
        }
    }
}

// 最小 CCP 2.1 从站：Calibration 面板以 CRO 0x600 发请求，脚本以 DTO 0x700 应答。
on message 0x600 {
    let cmd = frame_byte(0);
    let ctr = frame_byte(1);
    let addr = frame_byte(4) * 16777216 + frame_byte(5) * 65536 + frame_byte(6) * 256 + frame_byte(7);
    let rc = 0;
    let d0 = 0;
    let d1 = 0;
    let d2 = 0;
    let d3 = 0;
    let d4 = 0;

    if (cmd == 0x01) {                       // CONNECT
        if (frame_byte(2) + frame_byte(3) * 256 == 1) {
            connected = true;
        } else {
            rc = 1;
        }
    } else if (cmd == 0x1B) {                // GET_CCP_VERSION
        d0 = 2;
        d1 = 1;
    } else if (cmd == 0x17) {                // EXCHANGE_ID
        d0 = 0x53;
        d1 = 0x49;
        d2 = 0x4D;                           // "SIM"
    } else if (cmd == 0x07) {                // DISCONNECT
        connected = false;
    } else if (!connected) {
        rc = 0x30;
    } else if (cmd == 0x02) {                // SET_MTA
        mta = addr;
    } else if (cmd == 0x04) {                // UPLOAD
        let len = frame_byte(2);
        let off = mta - 0x2000;
        if (off < 0 || off + len > 256) {
            rc = 1;
        } else {
            d0 = mem[off];
            d1 = mem[off + 1];
            d2 = mem[off + 2];
            d3 = mem[off + 3];
            d4 = mem[off + 4];
            mta += len;
        }
    } else if (cmd == 0x0F) {                // SHORT_UP
        let len = frame_byte(2);
        let off = addr - 0x2000;
        if (off < 0 || off + len > 256) {
            rc = 1;
        } else {
            d0 = mem[off];
            d1 = mem[off + 1];
            d2 = mem[off + 2];
            d3 = mem[off + 3];
            d4 = mem[off + 4];
        }
    } else if (cmd == 0x03) {                // DNLOAD
        let len = frame_byte(2);
        let off = mta - 0x2000;
        if (off < 0 || off + len > 256) {
            rc = 1;
        } else {
            for (let i = 0; i < len; i += 1) {
                mem[off + i] = frame_byte(3 + i);
            }
            mta += len;
        }
    } else {
        rc = 1;
    }

    let b = bytes(8);
    b[0] = 0xFF;
    b[1] = ctr;
    b[2] = rc;
    b[3] = d0;
    b[4] = d1;
    b[5] = d2;
    b[6] = d3;
    b[7] = d4;
    send(0x700, b);
}
"#;

/// Writes the built-in starter database next to a fresh project file, so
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
    std::fs::write(&sample_dbc, crate::sample_data::SAMPLE_DBC)
        .map_err(|e| format!("sample.dbc: {e}"))?;

    let mut app = App::headless();
    app.remove_channel(1);
    app.settle();
    replace_can_dbc(&mut app, 0, "builtin:sample.dbc", &sample_dbc);
    seed_sample_entries(&mut app);
    seed_sample_values(&mut app);
    seed_sample_script(&mut app, &dir.join("scripts"))?;
    seed_sample_band_set(&mut app);
    seed_sample_panel(&mut app);
    seed_sample_workspace(&mut app);
    for spec in &SAMPLE_SIGNALS {
        let key = app.can_key(spec.ch, spec.id, false, spec.name.to_string());
        chart_select_key(&mut app, key);
    }
    if let Some(graphic) = app.graphics.first_mut() {
        graphic.stacked = true;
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

/// One linked standalone script simulating the body ECU. The project saves
/// only the relative path; the source itself lives in the `.rxcan`.
fn seed_sample_script(app: &mut App, scripts: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(scripts).map_err(|error| format!("sample scripts: {error}"))?;
    let path = scripts.join("body_ecu.rxcan");
    std::fs::write(&path, SAMPLE_SCRIPT).map_err(|error| format!("body_ecu.rxcan: {error}"))?;
    app.send(BusCommand::AddNode {
        name: "Body ECU".to_string(),
        channel: 0,
        attached: None,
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

fn seed_sample_values(app: &mut App) {
    if app.values_windows.is_empty() {
        app.new_values_window();
    }
    for spec in &SAMPLE_SIGNALS {
        let key = app.can_key(spec.ch, spec.id, false, spec.name.to_string());
        app.set_win_signal(crate::workspace::PopupTarget::Values(0), key, true);
    }
    if let Some(window) = app.values_windows.first_mut() {
        window.columns = 1;
        for row in &mut window.rows {
            match row.key.name() {
                "EngineSpeed" => {
                    row.band_set_id = Some(SAMPLE_SCRIPT_BAND_SET.to_string());
                    row.bar = crate::observe::ValueBar::Bands;
                    row.digits = 0;
                }
                "ThrottlePos" => {
                    row.bar = crate::observe::ValueBar::Range;
                    row.digits = 0;
                }
                "VehicleSpeed" => {
                    row.bar = crate::observe::ValueBar::Range;
                    row.digits = 1;
                }
                _ => {}
            }
        }
    }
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
    let left = app.can_key(0, 0x502, false, "LeftLight".to_string()).text();
    let right = app
        .can_key(0, 0x502, false, "RightLight".to_string())
        .text();
    app.panel_pages = vec![serde_json::json!({
        "format": "roxy-can.panel-page",
        "version": 1,
        "page": {
            "name": "Car lights",
            "width": 80,
            "height": 24,
            "widgets": [
                {
                    "kind": "button",
                    "label": "Toggle lights",
                    "action": "send",
                    "frame": {
                        "protocol": "can",
                        "bus": 0,
                        "id": 1281,
                        "extended": false,
                        "data": "01"
                    },
                    "x": 28, "y": 8, "w": 24, "h": 1
                },
                {
                    "kind": "lamp",
                    "label": "Left light",
                    "source": left,
                    "threshold": 0.5,
                    "color": 2,
                    "x": 17, "y": 12, "w": 18, "h": 1
                },
                {
                    "kind": "value",
                    "label": "Right light",
                    "source": right,
                    "digits": 0,
                    "x": 43, "y": 12, "w": 18, "h": 2
                }
            ]
        }
    })];
}

/// Pre-opens the Calibration panel with the simulated ECU's FlashInterval
/// VALUE, and focuses the Car lights panel page when switching to Panel mode.
fn seed_sample_workspace(app: &mut App) {
    app.project_workspace = Some(serde_json::json!({
        "nativeWorkspace": {
            "dock": {
                "columns": [
                    {
                        "weight": 1200,
                        "slots": [
                            { "id": 1, "panel": { "kind": "calibration", "id": 0 }, "weight": 24 },
                            { "id": 2, "panel": { "kind": "graphic", "id": 1 }, "weight": 16 }
                        ]
                    },
                    {
                        "weight": 800,
                        "slots": [
                            { "id": 3, "panel": { "kind": "trace", "id": 1 }, "weight": 17 },
                            { "id": 4, "panel": { "kind": "messages", "id": 1 }, "weight": 15 },
                            { "id": 5, "panel": { "kind": "values", "id": 1 }, "weight": 18 }
                        ]
                    }
                ],
                "next_slot": 6
            },
            "panelPage": "page1"
        },
        "nativeCalibration": {
            "config": {
                "bus": 0,
                "croId": 1536,
                "dtoId": 1792,
                "stationAddress": 1,
                "timeoutMs": 500,
                "retries": 2,
                "values": [
                    {
                        "id": 1,
                        "name": "FlashInterval",
                        "address": 8192,
                        "valueType": "u16",
                        "endian": "little",
                        "factor": 1.0,
                        "offset": 0.0,
                        "unit": "ms",
                        "min": 50.0,
                        "max": 2000.0,
                        "readOnly": false
                    }
                ]
            },
            "baselines": {},
            "current": {},
            "selected": 1
        }
    }));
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
        assert!(!databases.join("motbus.dbc").exists());
        let scripts = databases.parent().expect("project folder").join("scripts");
        assert!(scripts.join("body_ecu.rxcan").exists());
        let json = std::fs::read_to_string(&project).expect("project json");
        let parsed: crate::model::ProjectV2 = serde_json::from_str(&json).expect("project parses");
        assert_eq!(
            parsed.settings.nodes.len(),
            1,
            "sample ships one body ECU script"
        );
        let node = &parsed.settings.nodes[0];
        assert_eq!(node.name, "Body ECU");
        assert_eq!(
            std::path::Path::new(&node.path),
            std::path::Path::new("scripts/body_ecu.rxcan")
        );
        assert_eq!(node.attached, None);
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
        let page = parsed.settings.panel_pages[0]
            .get("page")
            .expect("panel page");
        assert_eq!(page["name"], "Car lights");
        let widgets = page["widgets"].as_array().expect("widgets");
        let kinds: Vec<&str> = widgets
            .iter()
            .filter_map(|widget| widget.get("kind").and_then(|kind| kind.as_str()))
            .collect();
        assert_eq!(kinds, ["button", "lamp", "value"]);
        assert_eq!(widgets[0]["action"], "send");
        assert_eq!(widgets[0]["frame"]["id"], 1281);
        assert!(
            widgets[1]["source"]
                .as_str()
                .is_some_and(|source| source.contains("LeftLight")),
            "left light drives the Lamp widget"
        );
        assert!(
            widgets[2]["source"]
                .as_str()
                .is_some_and(|source| source.contains("RightLight")),
            "right light drives the Value widget"
        );
        let workspace = parsed
            .settings
            .workspace
            .as_ref()
            .expect("sample workspace");
        let dock = &workspace["nativeWorkspace"]["dock"];
        assert_eq!(
            dock["columns"][0]["slots"][0]["panel"]["kind"],
            "calibration"
        );
        assert_eq!(dock["columns"][0]["weight"], 1200);
        assert_eq!(dock["columns"][1]["weight"], 800);
        let mut kinds: Vec<&str> = dock["columns"]
            .as_array()
            .expect("dock columns")
            .iter()
            .flat_map(|column| column["slots"].as_array().expect("dock slots"))
            .filter_map(|slot| slot["panel"]["kind"].as_str())
            .collect();
        kinds.sort_unstable();
        assert_eq!(
            kinds,
            ["calibration", "graphic", "messages", "trace", "values"],
            "sample default workspace shows all five panels"
        );
        let calibration = &workspace["nativeCalibration"]["config"];
        assert_eq!(calibration["croId"], 0x600);
        assert_eq!(calibration["dtoId"], 0x700);
        assert_eq!(calibration["values"][0]["name"], "FlashInterval");
        assert_eq!(calibration["values"][0]["address"], 8192);
        assert_eq!(calibration["values"][0]["unit"], "ms");
        let paths: Vec<&str> = parsed
            .clusters
            .iter()
            .flat_map(|cluster| cluster.sources.iter())
            .filter_map(|source| match source {
                crate::model::ClusterSource::Dbc { path } => Some(path.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(paths.len(), 1);
        assert_eq!(
            std::path::Path::new(paths[0]),
            std::path::Path::new("databases/sample.dbc")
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
        assert_eq!(app.snap.channel_count, 1);
        assert!(
            app.can_paths(0)
                .iter()
                .all(|path| !path.starts_with("builtin:")),
            "the loaded bus points at a file"
        );
        assert_eq!(app.graphics[0].signals.len(), 3, "sample lanes carry over");
        assert_eq!(
            app.values_windows[0].rows.len(),
            3,
            "sample values rows carry over"
        );
        assert_eq!(app.snap.nodes.len(), 1, "the linked script reopens");
        assert_eq!(app.snap.nodes[0].source, SAMPLE_SCRIPT);
        assert!(
            app.band_sets
                .iter()
                .any(|set| set.id == SAMPLE_SCRIPT_BAND_SET)
        );
        assert_eq!(app.panel_pages.len(), 1, "the panel page reopens");
        assert_eq!(
            app.snap.tx.iter().filter(|entry| entry.active).count(),
            2,
            "only the background generator messages stay armed"
        );
        assert!(
            !app.snap.measuring,
            "opening the sample does not auto-start"
        );

        app.start_virtual();
        assert!(
            app.snap.nodes[0]
                .log
                .iter()
                .all(|line| !line.starts_with("[check]")),
            "the sample script has no assembly warnings: {:?}",
            app.snap.nodes[0].log
        );
        for step in 1..=100u64 {
            let now = step * 10_000;
            app.advance_clock(now);
            app.tick(now);
        }
        assert!(app.snap.frame_counter > 0, "the sample produces frames");

        app.send(BusCommand::PanelSendFrame {
            channel: 0,
            id: 0x501,
            extended: false,
            data: vec![1],
            physical: false,
            signals: Default::default(),
        });
        for step in 101..=260u64 {
            let now = step * 10_000;
            app.advance_clock(now);
            app.tick(now);
        }
        let mut saw_on = false;
        let mut saw_off_after_on = false;
        for frame in app.snap.trace.iter() {
            if frame.id != 0x502 {
                continue;
            }
            let level = frame.data[0] & 3;
            if level == 3 {
                saw_on = true;
            } else if level == 0 && saw_on {
                saw_off_after_on = true;
            }
        }
        assert!(saw_on, "the panel button switches both lights on");
        assert!(
            saw_off_after_on,
            "the script toggles the lights at the calibrated interval"
        );

        let reopened = write_sample_project(&dir).expect("existing sample reopens");
        assert_eq!(reopened, project, "the same sample is reused");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
