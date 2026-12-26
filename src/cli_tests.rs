//! CLI tests: argument parsing is pure, and the run itself goes through a
//! real log on disk at high playback speed so the wall-clock loop finishes
//! in milliseconds.

use super::{
    Cli, CliOpts, ExportOpts, ScriptCheck, check_scripts, convert_log, export_signals_csv,
    parse_args, run,
};
use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
use crate::channel::NodeRole;
use crate::log::AscWriter;

fn flag_set(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

fn opts_of(cli: &Cli) -> &CliOpts {
    match cli {
        Cli::Run(o) => o,
        other => panic!("expected a run, got {other:?}"),
    }
}

#[test]
fn no_arguments_open_the_window() {
    assert!(matches!(parse_args(&[]).unwrap(), Cli::Gui));
}

#[test]
fn test_flags_need_a_project_and_produce_a_report() {
    let cli = parse_args(&flag_set(&[
        "--project",
        "p.rxproj",
        "--duration",
        "1",
        "--test",
        "--test-json",
        "out.json",
    ]))
    .unwrap();
    let Cli::Run(opts) = cli else {
        panic!("expected run");
    };
    assert!(opts.test_report);
    assert_eq!(opts.test_json.as_deref(), Some("out.json"));
    assert!(parse_args(&flag_set(&["--test"])).is_err());
}

#[test]
fn help_wins_over_the_rest_of_the_line() {
    for form in ["-h", "--help"] {
        let cli = parse_args(&flag_set(&[form, "--nonsense"])).unwrap();
        let Cli::Help(text) = cli else {
            panic!("expected help for {form}");
        };
        assert!(text.contains("--replay"), "{text}");
    }
}

#[test]
fn run_flags_parse_default_and_reject() {
    let cli = parse_args(&flag_set(&[
        "--replay",
        "run.asc",
        "--speed",
        "2.5",
        "--duration",
        "10",
        "--stats",
        "out.csv",
    ]))
    .unwrap();
    let o = opts_of(&cli);
    assert_eq!(o.replay.as_deref(), Some("run.asc"));
    assert_eq!(o.speed, 2.5);
    assert_eq!(o.duration_s, Some(10.0));
    assert_eq!(o.stats_csv.as_deref(), Some("out.csv"));

    let defaults = parse_args(&flag_set(&["--replay", "x.blf"])).unwrap();
    let o = opts_of(&defaults);
    assert_eq!(o.speed, 1.0);
    assert_eq!(o.duration_s, None);
    assert_eq!(o.stats_csv, None);

    let cases: &[(&[&str], &str)] = &[
        (&["--nonsense"], "unknown flag `--nonsense`"),
        (&["--replay"], "--replay needs a value"),
        (&["--speed"], "--speed needs a value"),
        (&["--speed", "abc"], "--speed wants a number"),
        (&["--speed", "0"], "--speed must be a positive number"),
        (&["--duration", "-1"], "--duration must be a positive"),
        (&["--replay", "a.asc", "--nope"], "unknown flag `--nope`"),
        (
            &["--replay", "a.asc", "--speed", "0"],
            "--speed must be a positive number",
        ),
        (&["--speed", "2"], "--replay"), // run needs its log
        (
            &["--check-script", "a.rxcan", "--replay", "a.asc"],
            "drop `--replay`",
        ),
        (
            &["--replay", "a.asc", "--profile", "ci"],
            "--profile` overlays a `--project`",
        ),
        (&["--fibex"], "--fibex needs a value"),
        (
            &["--fibex", "cluster.arxml"],
            "--fibex` belongs to `--vector-probe`",
        ),
        (
            &["--replay", "a.asc", "--fibex", "cluster.arxml"],
            "--fibex` belongs to `--vector-probe`",
        ),
    ];
    for (args, needle) in cases {
        let err = parse_args(&flag_set(args)).unwrap_err();
        assert!(err.contains(needle), "`{err}` should mention `{needle}`");
    }
}

/// The shipped `examples/` folder doubles as the language's living
/// corpus: every `.rxcan` there must compile against the current
/// language, so a regression (or a broken new example) fails loudly.
#[test]
fn every_shipped_example_compiles() {
    let mut checked = 0;
    let mut failures = Vec::new();
    for entry in std::fs::read_dir("examples").expect("examples dir exists") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rxcan") {
            continue;
        }
        checked += 1;
        let src = std::fs::read_to_string(&path).expect("readable example");
        if let Err(e) = crate::script::compile(&src) {
            failures.push(format!("{}: {e}", path.display()));
        }
    }
    assert!(checked >= 6, "the corpus is intact, found {checked}");
    assert!(failures.is_empty(), "examples must compile: {failures:?}");
}

/// `--dbc` / `--node` only mean something alongside `--check-script`; a
/// valid line collects scripts, databases and the node together.
#[test]
fn check_script_flags_parse_collect_and_reject() {
    for args in [
        vec!["--dbc", "a.dbc"],
        vec!["--node", "EngineECU"],
        vec!["--replay", "a.asc", "--dbc", "a.dbc"],
    ] {
        let err = parse_args(&flag_set(&args)).unwrap_err();
        assert!(err.contains("--check-script"), "{args:?}: {err}");
    }

    let cli = parse_args(&flag_set(&[
        "--check-script",
        "a.rxcan",
        "--check-script",
        "b.rxcan",
        "--dbc",
        "sample.dbc",
        "--node",
        "EngineECU",
    ]))
    .unwrap();
    let Cli::CheckScripts(check) = cli else {
        panic!("expected CheckScripts, got {cli:?}")
    };
    assert_eq!(check.scripts, ["a.rxcan", "b.rxcan"]);
    assert_eq!(check.dbcs, ["sample.dbc"]);
    assert_eq!(check.node.as_deref(), Some("EngineECU"));

    let single = parse_args(&flag_set(&["--check-script", "a.rxcan"])).unwrap();
    match single {
        Cli::CheckScripts(check) => assert_eq!(check.scripts, ["a.rxcan"]),
        other => panic!("expected CheckScripts, got {other:?}"),
    }
}

/// End to end: the headless gate runs the same assembly checks the GUI
/// does at node start -- reverse check names the node's unsent DBC
/// traffic, the range check names the out-of-bounds literal.
#[test]
fn check_scripts_with_dbc_runs_the_assembly_checks() {
    let dir = std::env::temp_dir();
    let dbc_path = dir.join("roxy_can_gate.dbc");
    let script_path = dir.join("roxy_can_gate.rxcan");
    std::fs::write(
        &dbc_path,
        r#"
VERSION ""

BS_:

BU_: EngineECU GearBox

BO_ 256 EngineStatus: 8 EngineECU
 SG_ RPM : 0|16@1+ (1,0) [0|8000] "rpm" GearBox

BO_ 257 EngineCmd: 8 EngineECU
 SG_ Target : 0|8@1+ (1,0) [0|100] "%" GearBox
"#,
    )
    .unwrap();
    std::fs::write(
        &script_path,
        r#"
on start {
    let b = bytes(8);
    send(0x100);
    set_sig(b, 0x100, "RPM", 9999);
}
"#,
    )
    .unwrap();

    let check = ScriptCheck {
        scripts: vec![script_path.to_string_lossy().into_owned()],
        dbcs: vec![dbc_path.to_string_lossy().into_owned()],
        node: Some("EngineECU".into()),
    };
    // The report carries the findings either way; only compile failures
    // flip the exit code, and this script compiles.
    let report = check_scripts(&check).unwrap_or_else(|r| r);
    assert!(
        report.contains("0x101"),
        "reverse check names EngineCmd: {report}"
    );
    assert!(report.contains("never sends them"), "{report}");
    assert!(report.contains("9999"), "range check named: {report}");
    assert!(report.contains("sends: 0x100"), "the send set is printed");
    std::fs::remove_file(&dbc_path).ok();
    std::fs::remove_file(&script_path).ok();
}

/// `--fibex` rides on `--vector-probe`: accepted there, carried into the
/// probe for validation and the configured open.
#[test]
fn the_fibex_flag_travels_with_the_vector_probe() {
    let cli = parse_args(&flag_set(&["--vector-probe", "--fibex", "cluster.arxml"])).unwrap();
    let Cli::VectorProbe { fibex } = cli else {
        panic!("expected a vector probe");
    };
    assert_eq!(fibex.as_deref(), Some("cluster.arxml"));

    let cli = parse_args(&flag_set(&["--vector-probe"])).unwrap();
    let Cli::VectorProbe { fibex } = cli else {
        panic!("expected a vector probe");
    };
    assert!(fibex.is_none(), "no description given, none carried");
}

/// `--vector-tx-probe` is a bench diagnostic that runs alone: it names one
/// channel, refuses a negative index and a non-numeric one, and does not ride
/// with the FlexRay probe (the two open ports differently).
#[test]
fn the_vector_tx_probe_names_one_channel_and_runs_alone() {
    let cli = parse_args(&flag_set(&["--vector-tx-probe", "1"])).unwrap();
    let Cli::VectorTxProbe { channel } = cli else {
        panic!("expected a tx probe");
    };
    assert_eq!(channel, 1);
    for bad in [
        flag_set(&["--vector-tx-probe", "-1"]),
        flag_set(&["--vector-tx-probe", "ch1"]),
        flag_set(&["--vector-tx-probe", "0", "--vector-probe"]),
        flag_set(&["--vector-tx-probe", "0", "--replay", "a.asc"]),
        flag_set(&[
            "--export-csv",
            "a.blf",
            "--out",
            "x.csv",
            "--dbc",
            "a.dbc",
            "--vector-tx-probe",
            "1",
        ]),
    ] {
        assert!(
            parse_args(&bad).is_err(),
            "refused: {bad:?} -- got {:?}",
            parse_args(&bad).ok()
        );
    }
}

/// The profile rides on a project: accepted with one, stored for run().
#[test]
fn the_profile_flag_travels_with_the_project() {
    let cli = parse_args(&flag_set(&[
        "--project",
        "net.rxproj",
        "--duration",
        "5",
        "--profile",
        "ci",
    ]))
    .unwrap();
    let o = opts_of(&cli);
    assert_eq!(o.profile.as_deref(), Some("ci"));
    assert_eq!(o.project.as_deref(), Some("net.rxproj"));
}

/// The checker is the automation story for `.rxcan` files: a broken script
/// must name its file and its compile error, a good one must pass.
#[test]
fn check_scripts_compile_and_report() {
    let dir = std::env::temp_dir();
    let good = dir.join("roxy_can_check_good.rxcan");
    let bad = dir.join("roxy_can_check_bad.rxcan");
    let missing = dir.join("roxy_can_check_missing.rxcan");
    std::fs::write(&good, "on start { print(\"up\"); }").unwrap();
    std::fs::write(&bad, "on timer 0 { }").unwrap();

    let ok = check_scripts(&ScriptCheck {
        scripts: vec![good.to_string_lossy().to_string()],
        dbcs: Vec::new(),
        node: None,
    })
    .unwrap();
    assert!(ok.contains("ok"), "{ok}");
    assert!(ok.contains("1 handlers"), "{ok}");

    let report = check_scripts(&ScriptCheck {
        scripts: vec![
            bad.to_string_lossy().to_string(),
            missing.to_string_lossy().to_string(),
        ],
        dbcs: Vec::new(),
        node: None,
    })
    .unwrap_err();
    assert!(report.contains("positive"), "{report}");
    assert!(
        report.contains("(os error"),
        "missing file explains itself: {report}"
    );

    std::fs::remove_file(&good).ok();
    std::fs::remove_file(&bad).ok();
}

fn write_log(name: &str, frames: usize, step_us: u64) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(name);
    let mut w = AscWriter::new(&path.to_string_lossy()).unwrap();
    for i in 0..frames {
        let mut f = CanFrame {
            t_us: i as u64 * step_us,
            channel: 0,
            id: 0x100,
            extended: false,
            len: 2,
            data: [0; MAX_CAN_FD_LEN],
            dir: Direction::Rx,
            flags: FrameFlags::NONE,
        };
        f.data[0] = (i % 256) as u8;
        w.write(&f).unwrap();
    }
    w.finish().unwrap();
    path
}

fn tmp(name: &str) -> String {
    std::env::temp_dir()
        .join(name)
        .to_string_lossy()
        .into_owned()
}

#[test]
fn a_cli_replay_runs_the_log_and_exports() {
    let log = write_log("roxy_can_cli_replay.asc", 100, 10_000);
    let stats = tmp("roxy_can_cli_stats.csv");
    let report = run(&CliOpts {
        replay: Some(log.to_string_lossy().into_owned()),
        project: None,
        profile: None,
        speed: 50.0, // a 1 s log finishes in ~20 ms of wall clock
        fast: false,
        duration_s: None,
        stats_csv: Some(stats.clone()),
        test_report: false,
        test_json: None,
    })
    .unwrap();

    assert!(report.contains("frames     : 100"), "{report}");
    assert!(report.contains("end of log"), "{report}");
    assert!(report.contains("at 50x"), "{report}");

    let csv = std::fs::read_to_string(&stats).unwrap();
    assert!(csv.starts_with("bus,id,name,count"), "{csv}");
    assert!(
        report.contains("stats csv"), // no stats path → no report line
        "{report}"
    );

    std::fs::remove_file(&log).ok();
    std::fs::remove_file(&stats).ok();
}

#[test]
fn the_duration_flag_stops_before_the_log_ends() {
    let log = write_log("roxy_can_cli_duration.asc", 100, 10_000);
    let started = std::time::Instant::now();
    let report = run(&CliOpts {
        replay: Some(log.to_string_lossy().into_owned()),
        project: None,
        profile: None,
        speed: 1.0,
        fast: false,
        duration_s: Some(0.05),
        stats_csv: None,
        test_report: false,
        test_json: None,
    })
    .unwrap();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "the duration limit must actually stop the run"
    );
    assert!(report.contains("duration limit"), "{report}");
    let frames: u64 = report
        .lines()
        .find_map(|l| l.strip_prefix("  frames     : "))
        .expect("the report counts frames")
        .parse()
        .unwrap();
    assert!(
        (1..100).contains(&frames),
        "some frames flowed but not the whole log: {frames}"
    );
    std::fs::remove_file(&log).ok();
}

#[test]
fn a_missing_log_reports_instead_of_running() {
    let err = run(&CliOpts {
        replay: Some(tmp("roxy_can_cli_no_such_log.asc")),
        project: None,
        profile: None,
        speed: 1.0,
        fast: false,
        duration_s: None,
        stats_csv: None,
        test_report: false,
        test_json: None,
    })
    .unwrap_err();
    assert!(err.contains("log load failed"), "{err}");
}

/// `--project`: the saved project simulates headless. The generator
/// entries saved active in the project drive the virtual bus, and the
/// stats CSV comes out the far end -- the CI story for simulation
/// setups.
#[test]
fn a_project_simulates_headless_until_the_duration_stops_it() {
    let mut app = crate::app::App::headless();
    app.add_tx(0, 0x100);
    app.settle();
    // Command-driven, so the core (not a stale UI copy) holds the
    // activated entry the project save must record.
    app.send(crate::bus::BusCommand::SetEntryActive {
        ch: 0,
        id: 0x100,
        on: true,
    });
    // 角色开关允许发送：EngineECU 模拟（随工程保存）。
    app.set_node_role(0, "EngineECU", NodeRole::Simulated);
    app.send(crate::bus::BusCommand::SetEntryCycle {
        ch: 0,
        id: 0x100,
        cycle_us: 10_000,
    });
    app.settle();
    let project = std::env::temp_dir().join("roxy_can_cli_sim.rxproj");
    assert!(app.save_project(Some(project.clone())), "save writes");
    app.stop();

    let stats = tmp("roxy_can_cli_sim_stats.csv");
    let report = run(&CliOpts {
        replay: None,
        project: Some(project.to_string_lossy().into_owned()),
        profile: None,
        speed: 1.0,
        fast: false,
        duration_s: Some(0.2),
        stats_csv: Some(stats.clone()),
        test_report: false,
        test_json: None,
    })
    .unwrap();
    assert!(report.contains("simulation finished"), "{report}");
    assert!(report.contains("sim clock"), "{report}");

    let frames: u64 = report
        .lines()
        .find_map(|l| l.strip_prefix("  frames     : "))
        .expect("the report counts frames")
        .parse()
        .unwrap();
    assert!(
        (10..500).contains(&frames),
        "a 100 ms entry ran for ~0.2 s of wall clock: {frames}"
    );
    let csv = std::fs::read_to_string(&stats).unwrap();
    assert!(
        csv.contains("EngineStatus"),
        "the stats csv names the simulated message: {csv}"
    );

    std::fs::remove_file(&project).ok();
    std::fs::remove_file(&stats).ok();
}

#[test]
fn run_flag_combinations_validate() {
    let cases: &[(&[&str], &str)] = &[
        (&["--project", "p.rxproj"], "--duration"),
        (&["--project", "p.rxproj", "--speed", "2"], "--speed"),
        (&["--fast"], "--fast"),
        (
            &["--project", "p.rxproj", "--duration", "1", "--fast"],
            "--fast",
        ),
        (
            &["--replay", "a.asc", "--fast", "--speed", "2"],
            "cannot be combined",
        ),
        (
            &["--convert", "a.blf", "b.asc", "--replay", "a.asc"],
            "on its own",
        ),
        (&["--convert", "a.blf", "b.csv"], "must end in .asc"),
    ];
    for (args, needle) in cases {
        let err = parse_args(&flag_set(args)).unwrap_err();
        assert!(err.contains(needle), "`{err}` should mention `{needle}`");
    }

    // A project + log is the replay-regression combination: the log supplies
    // the bus source and the project supplies scripts/definitions, so the log
    // already bounds the run and --duration is optional.
    let combined = parse_args(&flag_set(&[
        "--project",
        "p.rxproj",
        "--replay",
        "a.asc",
        "--fast",
        "--test",
    ]))
    .unwrap();
    let opts = opts_of(&combined);
    assert_eq!(opts.project.as_deref(), Some("p.rxproj"));
    assert_eq!(opts.replay.as_deref(), Some("a.asc"));
    assert_eq!(opts.source(), super::RunSource::Replay);
    assert!(opts.fast);
    assert_eq!(opts.duration_s, None);
    assert!(opts.test_report);
}

/// `--convert` is a pure stream transform: every frame crosses with its
/// timestamp, id, and payload -- the BLF→ASC story without touching the
/// replay or recording semantics.
#[test]
fn convert_transcodes_a_log_to_asc_losslessly() {
    let src = write_log("roxy_can_convert_in.asc", 7, 1_000);
    let out = tmp("roxy_can_convert_out.asc");
    let report = convert_log(src.to_string_lossy().as_ref(), &out).unwrap();
    assert!(report.contains("7 frame(s)"), "{report}");

    let text = std::fs::read_to_string(&out).unwrap();
    let frames = crate::log::asc::parse_asc(&text);
    assert_eq!(frames.len(), 7, "every frame crossed");
    assert_eq!(frames[3].id, 0x100);
    assert_eq!(frames[3].data[0], 3, "payloads are exact");

    // Round-tripping again yields the same frames (the ASC header's
    // wall-clock date line differs, but no frame data does). CanFrame
    // has no PartialEq, so compare the identity tuple.
    let again = tmp("roxy_can_convert_again.asc");
    convert_log(&out, &again).unwrap();
    let sig = |frames: &[CanFrame]| -> Vec<(u64, u8, u32, bool, u8)> {
        frames
            .iter()
            .map(|f| (f.t_us, f.channel, f.id, f.extended, f.len))
            .collect()
    };
    let first = crate::log::asc::parse_asc(&std::fs::read_to_string(&out).unwrap());
    let second = crate::log::asc::parse_asc(&std::fs::read_to_string(&again).unwrap());
    assert_eq!(sig(&first), sig(&second), "ASC->ASC is frame-stable");
    let payload_stable = first
        .iter()
        .zip(second.iter())
        .all(|(a, b)| a.data == b.data);
    assert!(payload_stable, "payloads are stable too");
    std::fs::remove_file(&src).ok();
    std::fs::remove_file(&out).ok();
    std::fs::remove_file(&again).ok();
}

/// The transcode is not CAN-only: a FlexRay log crosses into ASC with its
/// rows in place, so `--convert` can hand a mixed recording to a tool that
/// only reads ASC.
#[test]
fn convert_carries_flexray_rows_across() {
    let src = std::env::temp_dir().join("roxy_can_convert_mixed.blf");
    {
        let mut w = crate::log::blf::BlfWriter::create(&src.to_string_lossy()).unwrap();
        for i in 0..20u64 {
            let mut f = CanFrame {
                t_us: i * 2_000,
                channel: 0,
                id: 0x100,
                extended: false,
                len: 2,
                data: [0; MAX_CAN_FD_LEN],
                dir: Direction::Rx,
                flags: FrameFlags::NONE,
            };
            f.data[0] = i as u8;
            w.write(&f);
            w.write_fr(&crate::trace::FrRow {
                bus: 0,
                t_us: i * 2_000 + 1_000,
                ab: 0,
                slot: 13,
                cycle: i as u8 % 16,
                payload: vec![0xF0, i as u8],
                header_crc: 0,
                flags: 0,
                name: None,
            });
        }
        w.finish().unwrap();
    }
    let out = tmp("roxy_can_convert_mixed.asc");
    let report = convert_log(src.to_string_lossy().as_ref(), &out).unwrap();
    assert!(report.contains("20 frame(s)"), "{report}");
    assert!(report.contains("20 FlexRay row(s)"), "{report}");

    let (can, fr) = crate::log::asc::parse_asc_full(&std::fs::read_to_string(&out).unwrap());
    assert_eq!(can.len(), 20);
    assert_eq!(fr.len(), 20);
    assert_eq!(fr[3].slot, 13);
    assert_eq!(fr[3].payload, vec![0xF0, 3]);
    // Interleaved as recorded: a row sits between the frames around it.
    assert_eq!(can[3].t_us, 6_000);
    assert_eq!(fr[3].t_us, 7_000);
    assert!(
        fr.windows(2).all(|w| w[1].t_us > w[0].t_us)
            && can.windows(2).all(|w| w[1].t_us > w[0].t_us),
        "both sides keep their order"
    );
    std::fs::remove_file(&src).ok();
    std::fs::remove_file(&out).ok();
}

/// Broken inputs are refused before anything is written: a missing log
/// names the failure, and same-file conversion never truncates its own
/// input under the reader.
#[test]
fn convert_refuses_broken_inputs() {
    let out = tmp("roxy_can_convert_broken.asc");
    let err = convert_log(tmp("roxy_can_convert_missing.blf").as_str(), &out).unwrap_err();
    assert!(err.contains("log load failed"), "{err}");
    assert!(
        !std::path::Path::new(&out).exists(),
        "no output file for a failed load"
    );

    let src = write_log("roxy_can_convert_same.asc", 3, 1_000);
    let err = convert_log(
        src.to_string_lossy().as_ref(),
        src.to_string_lossy().as_ref(),
    )
    .unwrap_err();
    assert!(err.contains("same file"), "{err}");
    let text = std::fs::read_to_string(&src).unwrap();
    assert!(text.contains("End TriggerBlock"), "the input survived");
    std::fs::remove_file(&src).ok();
}

/// The composite CI story end to end: a saved project whose script node
/// transmits on a timer runs headless and the node's frames reach the
/// stats export -- no window, no user, full fidelity.
#[test]
fn a_project_node_script_drives_a_headless_simulation() {
    let script = std::env::temp_dir().join("roxy_can_cli_node.rxcan");
    let source = "on timer 50 { send(0x555, 1); }";
    std::fs::write(&script, source).expect("script file");
    let mut app = crate::app::App::headless();
    app.tx_list.retain(|t| t.channel != 0);
    app.send(crate::bus::BusCommand::SetNodes {
        nodes: vec![crate::config::NodeCfg {
            name: "beacon".to_string(),
            channel: 0,
            path: script.to_string_lossy().to_string(),
            source: source.to_string(),
            load_error: None,
            enabled: true,
            attached: None,
        }],
    });
    app.settle();
    // The orphan script gets adopted by the bus's first DBC node, and a
    // bound script is gated by its node's role: open the gate.
    app.set_node_role(0, "EngineECU", crate::app::NodeRole::Simulated);
    app.settle();
    let project = std::env::temp_dir().join("roxy_can_cli_node.rxproj");
    assert!(app.save_project(Some(project.clone())), "save writes");
    app.stop();

    let report = run(&CliOpts {
        replay: None,
        project: Some(project.to_string_lossy().into_owned()),
        profile: None,
        speed: 1.0,
        fast: false,
        duration_s: Some(0.3),
        stats_csv: None,
        test_report: false,
        test_json: None,
    })
    .unwrap();
    let frames: u64 = report
        .lines()
        .find_map(|l| l.strip_prefix("  frames     : "))
        .expect("the report counts frames")
        .parse()
        .unwrap();
    assert!(
        frames >= 3,
        "a 50 ms node timer must drive traffic for 0.3 s: {report}"
    );
    std::fs::remove_file(&project).ok();
}

/// `--profile` end to end: a project saved fully muted, a profile that
/// simulates EngineECU, and the overlay's traffic reaching the run. The
/// report names the profile; the project alone would have produced
/// nothing.
#[test]
fn a_profile_overlay_drives_a_muted_project() {
    use std::fs;

    let dir = std::env::temp_dir().join("roxy_can_cli_prof");
    fs::create_dir_all(dir.join("profiles")).unwrap();
    let project = dir.join("net.rxproj");

    // The fixture project: 0x100 entry enabled (the simulation setup the
    // user configured), everything else at defaults.
    let mut app = crate::app::App::headless();
    app.send(crate::bus::BusCommand::SetEntryActive {
        ch: 0,
        id: 0x100,
        on: true,
    });
    app.settle();
    assert!(
        app.save_project(Some(project.clone())),
        "fixture project saves: {}",
        app.status
    );
    fs::write(
        dir.join("profiles").join("ci.toml"),
        "[[node]]\nbus = \"CAN1\"\nnode = \"EngineECU\"\nrole = \"Simulated\"\n",
    )
    .unwrap();

    let report = run(&CliOpts {
        replay: None,
        project: Some(project.to_string_lossy().into_owned()),
        profile: Some("ci".to_string()),
        speed: 1.0,
        fast: false,
        // The engine entry runs at the 100 ms default cycle; half a
        // second leaves margin even when parallel tests slow the laps.
        duration_s: Some(0.5),
        stats_csv: None,
        test_report: false,
        test_json: None,
    })
    .unwrap();
    assert!(
        report.contains("profile    : profile `ci` applied"),
        "{report}"
    );
    let frames: u64 = report
        .lines()
        .find_map(|l| l.strip_prefix("  frames     : "))
        .expect("the report counts frames")
        .parse()
        .unwrap();
    assert!(
        frames >= 2,
        "the profile's Simulated node must drive the muted project: {report}"
    );
    fs::remove_dir_all(&dir).ok();
}

/// A profile that names a node the DBC never declared aborts the run
/// before any traffic -- loud failure is the profile contract.
#[test]
fn a_bad_profile_aborts_the_run_before_traffic() {
    use std::fs;

    let dir = std::env::temp_dir().join("roxy_can_cli_prof_bad");
    fs::create_dir_all(dir.join("profiles")).unwrap();
    let project = dir.join("net.rxproj");
    let mut app = crate::app::App::headless();
    assert!(
        app.save_project(Some(project.clone())),
        "fixture project saves: {}",
        app.status
    );
    fs::write(
        dir.join("profiles").join("typo.toml"),
        "[[node]]\nbus = \"CAN1\"\nnode = \"EngineEcu\"\nrole = \"Simulated\"\n",
    )
    .unwrap();

    let err = run(&CliOpts {
        replay: None,
        project: Some(project.to_string_lossy().into_owned()),
        profile: Some("typo".to_string()),
        speed: 1.0,
        fast: false,
        duration_s: Some(0.2),
        stats_csv: None,
        test_report: false,
        test_json: None,
    })
    .unwrap_err();
    assert!(err.contains("EngineEcu"), "{err}");
    fs::remove_dir_all(&dir).ok();
}

/// `--export-csv <log> --out <csv> --dbc <f>`: accepted, and every input
/// travels into the export options -- `--dbc` and `--fibex` both keep their
/// order, since the Nth `--fibex` is the description for FlexRay bus N.
/// `--export-csv` parses its definitions and is self-contained: it needs
/// `--out`, at least one signal definition, and refuses to share the line
/// with a run or probe.
#[test]
fn export_csv_flags_parse_and_validate() {
    let cli = parse_args(&flag_set(&[
        "--export-csv",
        "run.blf",
        "--out",
        "out.csv",
        "--dbc",
        "a.dbc",
        "--dbc",
        "b.dbc",
        "--fibex",
        "cluster.arxml",
        "--fibex",
        "other.arxml",
    ]))
    .unwrap();
    let Cli::Export(o) = cli else {
        panic!("expected an export, got {cli:?}");
    };
    assert_eq!(o.input, "run.blf");
    assert_eq!(o.out, "out.csv");
    assert_eq!(o.dbcs, ["a.dbc", "b.dbc"]);
    assert_eq!(o.fibex, ["cluster.arxml", "other.arxml"]);

    let cases: &[(&[&str], &str)] = &[
        (&["--export-csv", "a.blf"], "--out"),
        (
            &["--export-csv", "a.blf", "--out", "c.csv"],
            "signal definition",
        ),
        (
            &[
                "--export-csv",
                "a.blf",
                "--out",
                "c.csv",
                "--replay",
                "a.asc",
                "--dbc",
                "x.dbc",
            ],
            "on its own",
        ),
        (&["--out", "c.csv"], "--export-csv"),
    ];
    for (args, needle) in cases {
        let err = parse_args(&flag_set(args)).unwrap_err();
        assert!(err.contains(needle), "`{err}` should mention `{needle}`");
    }
}

/// End to end: a CAN log and a DBC produce a CSV whose rows carry the
/// physical value, raw integer, unit and message name for the defined
/// signal. The frame whose id the DBC does not name is skipped.
#[test]
fn export_csv_decodes_can_signals_through_the_dbc() {
    let dir = std::env::temp_dir();
    let dbc = dir.join("roxy_can_export.dbc");
    std::fs::write(
        &dbc,
        "VERSION \"\"\n\nBS_:\n\nBU_: ECU\n\nBO_ 256 EngineStatus: 8 ECU\n SG_ RPM : 0|16@1+ (1,0) [0|8000] \"rpm\" ECU\n",
    )
    .unwrap();
    let log = dir.join("roxy_can_export.asc");
    {
        let mut w = AscWriter::new(&log.to_string_lossy()).unwrap();
        for id in [0x100u32, 0x7FF] {
            let mut f = CanFrame {
                t_us: 1000,
                channel: 0,
                id,
                extended: false,
                len: 2,
                data: [0; MAX_CAN_FD_LEN],
                dir: Direction::Rx,
                flags: FrameFlags::NONE,
            };
            f.data[0] = 0x10; // 0x2710 = 10000 for the defined frame
            f.data[1] = 0x27;
            w.write(&f).unwrap();
        }
        w.finish().unwrap();
    }
    let out = tmp("roxy_can_export.csv");
    let report = export_signals_csv(&ExportOpts {
        input: log.to_string_lossy().into_owned(),
        out: out.clone(),
        dbcs: vec![dbc.to_string_lossy().into_owned()],
        fibex: Vec::new(),
    })
    .unwrap();
    // Two frames cross, but only the DBC-defined one decodes a signal.
    assert!(report.contains("1 signal row"), "{report}");
    assert!(report.contains("2 CAN"), "{report}");
    let csv = std::fs::read_to_string(&out).unwrap();
    assert!(
        csv.starts_with("time_us,bus,message,signal,value,raw,unit,label\n"),
        "{csv}"
    );
    assert!(
        csv.contains("1000,CAN0,EngineStatus,RPM,10000,10000,rpm,"),
        "{csv}"
    );
    std::fs::remove_file(&dbc).ok();
    std::fs::remove_file(&log).ok();
    std::fs::remove_file(&out).ok();
}

/// End to end against a real FlexRay capture: the export walks the FR queue
/// End to end against a real **two-cluster** FlexRay capture: the export walks
/// the FR queue and writes the header, and -- because one `--fibex` describes
/// one cluster -- it also reports what it could not decode. The generated
/// replay holds 29 738 rows of cluster 0 and 30 334 of cluster 1, so a
/// single description leaves exactly the second cluster undecoded; a
/// description for each bus leaves nothing behind.
#[test]
fn export_csv_walks_a_real_flexray_log() {
    let blf = std::path::Path::new(crate::test_assets::logging_blf_two());
    let arxml = std::path::Path::new(crate::test_assets::path("FlexRaySample.arxml"));
    if !blf.exists() || !arxml.exists() {
        println!("assets absent -- skipped");
        return;
    }
    let out = tmp("roxy_can_export_fr.csv");
    let one = export_signals_csv(&ExportOpts {
        input: blf.to_string_lossy().into_owned(),
        out: out.clone(),
        dbcs: Vec::new(),
        fibex: vec![arxml.to_string_lossy().into_owned()],
    })
    .unwrap();
    assert!(one.contains("60072 FlexRay frame(s)"), "{one}");
    assert!(
        one.contains("of them with no frame in the description"),
        "the cluster with no description is reported, not dropped quietly: {one}"
    );
    let csv = std::fs::read_to_string(&out).unwrap();
    assert!(
        csv.starts_with("time_us,bus,message,signal,value,raw,unit,label\n"),
        "{csv}"
    );
    // The bus column is the second field, so each row reads `,FR0 A,`.
    assert!(
        csv.contains(",FR0 A,") && !csv.contains(",FR1 A,"),
        "only bus 0 decodes: {}",
        &csv[..csv.len().min(200)]
    );

    let _both = export_signals_csv(&ExportOpts {
        input: blf.to_string_lossy().into_owned(),
        out: out.clone(),
        dbcs: Vec::new(),
        fibex: vec![
            arxml.to_string_lossy().into_owned(),
            arxml.to_string_lossy().into_owned(),
        ],
    })
    .unwrap();
    let csv = std::fs::read_to_string(&out).unwrap();
    assert!(
        csv.contains(",FR0 A,") && csv.contains(",FR1 A,"),
        "a description for each bus decodes both: {}",
        &csv[..csv.len().min(200)]
    );
    std::fs::remove_file(&out).ok();
}

/// `--test --test-json`: the machine report carries first-failure location,
/// timing and structured expected/actual/tolerance values; the text report
/// names the same failures and exits non-zero.
#[test]
fn a_project_test_report_localizes_failures_and_writes_json() {
    let script =
        std::env::temp_dir().join(format!("roxy_can_cli_tests_{}.rxcan", std::process::id()));
    let source = "on start {\n\
                  expect_near(\"near\", 1.0, 2.0, 0.25);\n\
                  expect_frame(\"missed\", 0x123, 100);\n\
                  test(\"started\", true);\n\
                  }\n";
    std::fs::write(&script, source).expect("script file");
    let mut app = crate::app::App::headless();
    app.tx_list.retain(|t| t.channel != 0);
    app.send(crate::bus::BusCommand::SetNodes {
        nodes: vec![crate::config::NodeCfg {
            name: "checks".to_string(),
            channel: 0,
            path: script.to_string_lossy().to_string(),
            source: source.to_string(),
            load_error: None,
            enabled: true,
            attached: None,
        }],
    });
    app.settle();
    app.set_node_role(0, "EngineECU", crate::app::NodeRole::Simulated);
    app.settle();
    let project =
        std::env::temp_dir().join(format!("roxy_can_cli_tests_{}.rxproj", std::process::id()));
    assert!(app.save_project(Some(project.clone())), "save writes");
    app.stop();

    let json_path = std::env::temp_dir().join(format!(
        "roxy_can_cli_tests_{}/report.json",
        std::process::id()
    ));
    let err = run(&CliOpts {
        replay: None,
        project: Some(project.to_string_lossy().into_owned()),
        profile: None,
        speed: 1.0,
        fast: false,
        duration_s: Some(0.15),
        stats_csv: None,
        test_report: true,
        test_json: Some(json_path.to_string_lossy().into_owned()),
    })
    .unwrap_err();
    assert!(err.contains("tests      : 3 run, 2 failed"), "{err}");
    assert!(err.contains("checks / near: 1 run, 1 failed"), "{err}");
    assert!(
        err.contains("FAIL checks / near: line 2 at ")
            && err.contains("expected 2.0 ± 0.25, got 1.0"),
        "{err}"
    );
    assert!(
        err.contains("FAIL checks / missed: line 3 at ")
            && err.contains("no frame 0x123 seen within 100 ms"),
        "{err}"
    );
    assert!(err.contains("checks / started: 1 run, 0 failed"), "{err}");

    let body: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(body["ok"], false);
    assert_eq!(body["source"], "simulation");
    assert!(body["replay"].is_null());
    assert_eq!(body["total"], 3);
    assert_eq!(body["passed"], 1);
    assert_eq!(body["failed"], 2);
    let tests = body["tests"].as_array().expect("tests array");
    let near = tests
        .iter()
        .find(|row| row["name"] == "near")
        .expect("near row");
    assert_eq!(near["node"], "checks");
    assert_eq!(near["passed"], false);
    assert_eq!(near["runs"], 1);
    assert_eq!(near["failures"], 1);
    assert_eq!(near["line"], 2);
    assert_eq!(near["failure_line"], 2);
    assert!(near["first_failure_time_s"].is_number());
    assert_eq!(
        near["first_failure_time_s"], near["last_failure_time_s"],
        "one failed call has the same first and last failure time"
    );
    assert_eq!(near["failure"]["kind"], "expect_near");
    assert_eq!(near["failure"]["expected"], 2.0);
    assert_eq!(near["failure"]["actual"], 1.0);
    assert_eq!(near["failure"]["tolerance"], 0.25);
    let missed = tests
        .iter()
        .find(|row| row["name"] == "missed")
        .expect("missed row");
    assert_eq!(missed["failure"]["kind"], "expect_frame");
    assert_eq!(
        missed["failure"]["message"],
        "no frame 0x123 seen within 100 ms"
    );
    let started = tests
        .iter()
        .find(|row| row["name"] == "started")
        .expect("started row");
    assert_eq!(started["passed"], true);
    assert!(started["failure"].is_null());

    std::fs::remove_file(&script).ok();
    std::fs::remove_file(&project).ok();
    std::fs::remove_dir_all(json_path.parent().unwrap()).ok();
}

/// The shipped CI fixture runs through the same `--project --test` path the
/// workflow uses, so a broken fixture fails `cargo test` before CI.
#[test]
fn shipped_ci_test_project_passes_headless() {
    let report = run(&CliOpts {
        replay: None,
        project: Some("examples/ci-tests/ci_tests.rxproj".to_string()),
        profile: None,
        speed: 1.0,
        fast: false,
        duration_s: Some(0.2),
        stats_csv: None,
        test_report: true,
        test_json: None,
    })
    .expect("shipped CI fixture passes its assertions");
    assert!(report.contains("tests      : 3 run, 0 failed"), "{report}");
    assert!(
        report.contains("CI Checks / addition: 1 run, 0 failed"),
        "{report}"
    );
}

/// `--project ... --replay <log> --test --test-json`: the fixed log drives the
/// bus while the project's script assertions run against it, and the report
/// names both inputs.
#[test]
fn a_project_replays_a_fixed_log_and_runs_its_assertions() {
    use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};

    let dir = std::env::temp_dir().join(format!("roxy_can_cli_regression_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let script = dir.join("regression.rxcan");
    let source = "let count = 0;\n\
                  on message 0x100 { count = count + 1; }\n\
                  on stop { test(\"saw all frames\", count == 5); }\n";
    std::fs::write(&script, source).expect("script file");
    let mut app = crate::app::App::headless();
    app.tx_list.retain(|t| t.channel != 0);
    app.send(crate::bus::BusCommand::SetNodes {
        nodes: vec![crate::config::NodeCfg {
            name: "checks".to_string(),
            channel: 0,
            path: script.to_string_lossy().to_string(),
            source: source.to_string(),
            load_error: None,
            enabled: true,
            attached: None,
        }],
    });
    app.settle();
    app.set_node_role(0, "EngineECU", crate::app::NodeRole::Simulated);
    app.settle();
    let project = dir.join("regression.rxproj");
    assert!(app.save_project(Some(project.clone())), "save writes");
    app.stop();

    let log = dir.join("fixed.asc");
    let mut writer = AscWriter::new(&log.to_string_lossy()).expect("asc writer");
    for i in 0..5u64 {
        writer
            .write(&CanFrame {
                t_us: i * 10_000,
                channel: 0,
                id: 0x100,
                extended: false,
                len: 2,
                data: [0; MAX_CAN_FD_LEN],
                dir: Direction::Rx,
                flags: FrameFlags::NONE,
            })
            .expect("write frame");
    }
    writer.finish().expect("finish asc");

    let json_path = dir.join("regression.json");
    let report = run(&CliOpts {
        replay: Some(log.to_string_lossy().into_owned()),
        project: Some(project.to_string_lossy().into_owned()),
        profile: None,
        speed: 1.0,
        fast: true,
        duration_s: None,
        stats_csv: None,
        test_report: true,
        test_json: Some(json_path.to_string_lossy().into_owned()),
    })
    .expect("fixed-log regression passes");
    assert!(report.contains("replay finished (end of log)"), "{report}");
    assert!(
        report.contains(&format!("project    : {}", project.display())),
        "{report}"
    );
    assert!(report.contains("frames     : 5"), "{report}");
    assert!(report.contains("tests      : 1 run, 0 failed"), "{report}");

    let body: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(body["source"], "replay");
    assert_eq!(body["fast"], true);
    assert_eq!(body["ok"], true);
    assert_eq!(body["project"], project.to_string_lossy().as_ref());
    assert_eq!(body["replay"], log.to_string_lossy().as_ref());
    assert_eq!(body["tests"][0]["name"], "saw all frames");
    assert_eq!(body["tests"][0]["runs"], 1);
    assert_eq!(body["tests"][0]["failures"], 0);

    let _ = std::fs::remove_dir_all(&dir);
}

/// The shipped replay-regression fixture mirrors the second CI smoke step:
/// a fixed log drives the project script and its assertion must pass.
#[test]
fn shipped_ci_regression_project_passes_headless() {
    let report = run(&CliOpts {
        replay: Some("examples/ci-tests/fixed.asc".to_string()),
        project: Some("examples/ci-tests/regression.rxproj".to_string()),
        profile: None,
        speed: 1.0,
        fast: true,
        duration_s: None,
        stats_csv: None,
        test_report: true,
        test_json: None,
    })
    .expect("shipped replay-regression fixture passes its assertions");
    assert!(report.contains("replay finished (end of log)"), "{report}");
    assert!(report.contains("at Fast"), "{report}");
    assert!(report.contains("frames     : 5"), "{report}");
    assert!(report.contains("tests      : 1 run, 0 failed"), "{report}");
}
