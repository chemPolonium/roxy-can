use super::*;
use serde_json::{Value, json};

fn can_cluster() -> Cluster {
    Cluster {
        id: ClusterId(1),
        kind: ClusterKind::Can,
        name: "CAN1".to_string(),
        aliases: vec!["Powertrain".to_string()],
        description: String::new(),
        sources: vec![ClusterSource::Arxml {
            path: "Matrix.arxml".to_string(),
            cluster: "CanCluster".to_string(),
        }],
        networks: vec![NetworkId(1)],
    }
}

fn fixture() -> Comm {
    let mut comm = Comm::default();
    comm.clusters.insert(ClusterId(1), can_cluster());

    comm.networks.insert(
        NetworkId(1),
        Network {
            id: NetworkId(1),
            cluster: ClusterId(1),
            name: "CAN1".to_string(),
            params: NetworkParams::Can(CanParams {
                bitrate_kbps: 500,
                fd_data_kbps: 2000,
                sample_point_permille: None,
            }),
        },
    );

    for (id, name) in [(17u64, "EngineData"), (18, "AbsData")] {
        comm.frames.insert(
            FrameId(id),
            Frame {
                id: FrameId(id),
                cluster: ClusterId(1),
                network: NetworkId(1),
                name: name.to_string(),
                length: 8,
                address: FrameAddress::Can {
                    id: if id == 17 { 0x100 } else { 0x200 },
                    extended: false,
                    fd: false,
                },
                timing: FrameTiming::default(),
                comment: String::new(),
                ethernet: None,
                pdu_mappings: if id == 17 { vec![MappingId(1)] } else { vec![] },
            },
        );
    }
    comm.frames.insert(
        FrameId(19),
        Frame {
            id: FrameId(19),
            cluster: ClusterId(1),
            network: NetworkId(1),
            name: "EngineDataExt".to_string(),
            length: 8,
            address: FrameAddress::Can {
                id: 0x101,
                extended: true,
                fd: false,
            },
            timing: FrameTiming::default(),
            comment: String::new(),
            ethernet: None,
            pdu_mappings: vec![MappingId(3)],
        },
    );

    for (id, name) in [(100u64, "EnginePdu"), (101, "EngineExtPdu")] {
        comm.pdus.insert(
            PduId(id),
            Pdu {
                id: PduId(id),
                name: name.to_string(),
                length: 8,
                kind: PduKind::Signal,
                header_type: ContainerHeaderType::Short,
                cycle_us: None,
                selector: None,
                secured: None,
                transformation: None,
                e2e: None,
            },
        );
    }
    comm.frame_pdu_mappings.insert(
        MappingId(1),
        FramePduMapping {
            id: MappingId(1),
            frame: FrameId(17),
            pdu: PduId(100),
            start_bit: 0,
            byte_order: ByteOrder::LittleEndian,
        },
    );
    comm.frame_pdu_mappings.insert(
        MappingId(3),
        FramePduMapping {
            id: MappingId(3),
            frame: FrameId(19),
            pdu: PduId(101),
            start_bit: 0,
            byte_order: ByteOrder::LittleEndian,
        },
    );

    for (id, pdu, name) in [
        (42u64, 100u64, "Speed"),
        (43, 100, "Temp"),
        (44, 101, "Speed"),
    ] {
        comm.signals.insert(
            SignalId(id),
            Signal {
                id: SignalId(id),
                pdu: PduId(pdu),
                name: name.to_string(),
                system_signal: None,
                length: 16,
                start_bit: 0,
                byte_order: ByteOrder::LittleEndian,
                update_bit: None,
                signed: false,
                float: false,
                factor: 0.1,
                offset: 0.0,
                unit: "km/h".to_string(),
                min: Some(0.0),
                max: Some(250.0),
                min_open: false,
                max_open: false,
                initial_raw: Some(0.0),
                values: vec![],
                base_type: None,
                compu: None,
                comment: String::new(),
                transformation: None,
                group: None,
                mux: Vec::new(),
            },
        );
    }
    comm.signal_pdu_mappings.insert(
        MappingId(2),
        SignalPduMapping {
            id: MappingId(2),
            signal: SignalId(42),
            pdu: PduId(100),
            start_bit: 0,
            byte_order: ByteOrder::LittleEndian,
            update_bit: None,
        },
    );

    comm.issues.push(Issue::warning(
        IssueKind::LengthConvention,
        "frame lengths are payload lengths",
    ));
    comm
}

#[test]
fn element_ids_are_order_independent() {
    let sources = [
        "arxml:1:/Pkg/Frames/A",
        "arxml:1:/Pkg/Frames/B",
        "arxml:1:/Pkg/Signals/A",
    ];
    let mut forward = ElementIds::new();
    let expected: Vec<u64> = sources
        .iter()
        .map(|source| forward.assign(ElementKind::Frame, source))
        .collect();

    let mut backward = ElementIds::new();
    for source in sources.iter().rev() {
        backward.assign(ElementKind::Frame, source);
    }
    let actual: Vec<u64> = sources
        .iter()
        .map(|source| backward.id_for(ElementKind::Frame, source).unwrap())
        .collect();

    assert_eq!(actual, expected);
    assert_eq!(
        forward.id_for(ElementKind::Frame, sources[0]),
        backward.id_for(ElementKind::Frame, sources[0])
    );
}

#[test]
fn ids_do_not_collide_across_many_sources() {
    let mut ids = ElementIds::new();
    let mut seen = std::collections::BTreeSet::new();
    for index in 0..10_000 {
        let id = ids.assign(ElementKind::Signal, &format!("arxml:1:/S/{index}"));
        assert!(id != 0);
        assert!(seen.insert(id), "duplicate id {id}");
    }
}

#[test]
fn cluster_ids_are_monotonic_and_never_reused() {
    let mut ids = ClusterIds::default();
    let first = ids.allocate();
    let second = ids.allocate();
    assert!(second > first);
    let mut ids = ClusterIds::new(5);
    assert_eq!(ids.allocate(), ClusterId(5));
    assert_eq!(ids.allocate(), ClusterId(6));
}
#[test]
fn comm_lookup_and_integrity() {
    let mut comm = fixture();
    assert_eq!(
        comm.frame_by_name(ClusterId(1), "EngineData").unwrap().id,
        FrameId(17)
    );
    assert_eq!(
        comm.signal_by_name(comm.frames.get(&FrameId(17)).unwrap(), "Speed")
            .len(),
        1
    );
    assert!(comm.integrity_issues().is_empty());

    comm.clusters.remove(&ClusterId(1));
    let issues = comm.integrity_issues();
    assert!(
        issues
            .iter()
            .any(|issue| issue.kind == IssueKind::DanglingRef)
    );
}

#[test]
fn signal_physical_range_and_initial_value() {
    let comm = fixture();
    let signal = comm.signals.get(&SignalId(42)).unwrap();
    assert!((signal.physical(100.0) - 10.0).abs() < 1e-9);
    assert_eq!(signal.initial_physical(), Some(0.0));
}

fn cluster_cfg(id: u32, kind: ClusterKind, name: &str) -> ClusterCfg {
    ClusterCfg {
        id,
        kind,
        name: name.to_string(),
        bus: None,
        aliases: vec![],
        sources: vec![ClusterSource::Arxml {
            path: "Matrix.arxml".to_string(),
            cluster: format!("{name}Cluster"),
        }],
        can: (kind == ClusterKind::Can).then(CanCfg::default),
        flexray: (kind == ClusterKind::FlexRay).then(FlexRayCfg::default),
        ether: (kind == ClusterKind::Ethernet).then(EtherCfg::default),
        node_roles: Default::default(),
    }
}

#[test]
fn schema_v2_roundtrips_the_workspace_section() {
    let mut project = ProjectV2::new(vec![
        cluster_cfg(1, ClusterKind::Can, "CAN1"),
        cluster_cfg(2, ClusterKind::Ethernet, "ETH1"),
    ]);
    project.settings.workspace = Some(json!({
        "graphics": [{ "signals": ["sig:1:17:42"] }],
        "panelBook": { "pages": [] }
    }));

    let text = serde_json::to_string_pretty(&project).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["format"], PROJECT_FORMAT);
    assert_eq!(value["version"], 2);
    assert_eq!(value["nextClusterId"], 3);
    assert_eq!(value["clusters"][1]["kind"], "ethernet");
    assert_eq!(
        value["workspace"]["graphics"][0]["signals"][0],
        "sig:1:17:42"
    );

    let parsed: ProjectV2 = serde_json::from_value(value).unwrap();
    assert_eq!(parsed, project);
}

#[test]
fn hardware_attachment_round_trips_with_the_project() {
    let mut project = ProjectV2::default();
    project.hardware.push(HwCfg {
        cluster_id: 7,
        driver: "Vector".to_string(),
        channel: 2,
    });
    let text = serde_json::to_value(&project).unwrap();
    assert_eq!(text["hardware"][0]["clusterId"], 7);
    assert_eq!(text["hardware"][0]["driver"], "Vector");
    let back: ProjectV2 = serde_json::from_value(text).unwrap();
    assert_eq!(back.hardware, project.hardware);
}
