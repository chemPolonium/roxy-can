use super::*;

fn signal(id: u64, start: u32, length: u32) -> Signal {
    Signal {
        id: SignalId(id),
        pdu: PduId(10),
        name: format!("S{id}"),
        system_signal: None,
        length,
        start_bit: start,
        byte_order: ByteOrder::LittleEndian,
        update_bit: None,
        signed: false,
        float: false,
        factor: 1.0,
        offset: 0.0,
        unit: String::new(),
        min: None,
        max: None,
        min_open: false,
        max_open: false,
        initial_raw: None,
        values: Vec::new(),
        base_type: None,
        compu: None,
        comment: String::new(),
        transformation: None,
        group: None,
        mux: Vec::new(),
    }
}

fn base_comm() -> Comm {
    let mut comm = Comm::default();
    comm.clusters.insert(
        ClusterId(1),
        Cluster {
            id: ClusterId(1),
            kind: ClusterKind::Can,
            name: "CAN1".to_string(),
            aliases: Vec::new(),
            description: String::new(),
            sources: Vec::new(),
            networks: vec![NetworkId(1)],
        },
    );
    comm.networks.insert(
        NetworkId(1),
        Network {
            id: NetworkId(1),
            cluster: ClusterId(1),
            name: "CAN1".to_string(),
            params: NetworkParams::Can(CanParams::default()),
        },
    );
    comm.pdus.insert(
        PduId(10),
        Pdu {
            id: PduId(10),
            name: "P10".to_string(),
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
    comm.frame_pdu_mappings.insert(
        MappingId(1),
        FramePduMapping {
            id: MappingId(1),
            frame: FrameId(1),
            pdu: PduId(10),
            start_bit: 8,
            byte_order: ByteOrder::LittleEndian,
        },
    );
    comm.frames.insert(
        FrameId(1),
        Frame {
            id: FrameId(1),
            cluster: ClusterId(1),
            network: NetworkId(1),
            name: "F1".to_string(),
            length: 8,
            address: FrameAddress::Can {
                id: 0x100,
                extended: false,
                fd: false,
            },
            timing: FrameTiming::default(),
            comment: String::new(),
            ethernet: None,
            pdu_mappings: vec![MappingId(1)],
        },
    );
    comm
}

fn add_signal(comm: &mut Comm, signal: Signal) {
    let id = signal.id;
    let pdu = signal.pdu;
    comm.signal_pdu_mappings.insert(
        MappingId(id.0),
        SignalPduMapping {
            id: MappingId(id.0),
            signal: id,
            pdu,
            start_bit: signal.start_bit,
            byte_order: signal.byte_order,
            update_bit: None,
        },
    );
    comm.signals.insert(id, signal);
}

fn plan(comm: &Comm) -> DecodePlan {
    let (plan, issues) = build_decode_plan(comm, comm.frames.get(&FrameId(1)).unwrap(), 1);
    assert!(issues.is_empty());
    plan
}

#[test]
fn decodes_physical_values_through_frame_offset() {
    let mut comm = base_comm();
    let mut speed = signal(100, 0, 16);
    speed.factor = 0.1;
    add_signal(&mut comm, speed);
    let plan = plan(&comm);
    let decoded = decode_payload(&comm, &plan, &[0, 0x34, 0x12, 0, 0, 0, 0, 0]);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].raw, 0x1234);
    assert!((decoded[0].physical.unwrap() - 466.0).abs() < 1e-9);
}

#[test]
fn encodes_physical_values_and_reads_them_back() {
    let mut comm = base_comm();
    let mut speed = signal(100, 0, 16);
    speed.factor = 0.1;
    add_signal(&mut comm, speed);
    let plan = plan(&comm);
    let mut payload = [0u8; 8];
    let written = encode_payload(&comm, &plan, &[(SignalId(100), 250.0)], &mut payload);
    assert_eq!(written, 1);
    assert_eq!(&payload[1..3], &[0xC4, 0x09]);
    let decoded = decode_payload(&comm, &plan, &payload);
    assert!((decoded[0].physical.unwrap() - 250.0).abs() < 1e-9);
}

#[test]
fn decodes_signed_and_float_signals() {
    let mut comm = base_comm();
    let mut signed = signal(100, 0, 12);
    signed.signed = true;
    add_signal(&mut comm, signed);
    let mut float = signal(101, 16, 32);
    float.float = true;
    add_signal(&mut comm, float);
    let plan = plan(&comm);

    let mut payload = [0u8; 8];
    payload[1] = 0xFF;
    payload[2] = 0x0F;
    let bits = f32::to_bits(1.5);
    payload[3..7].copy_from_slice(&bits.to_le_bytes());
    let decoded = decode_payload(&comm, &plan, &payload);
    let signed_value = decoded
        .iter()
        .find(|value| value.signal == SignalId(100))
        .unwrap();
    assert!((signed_value.physical.unwrap() + 1.0).abs() < 1e-9);
    let float_value = decoded
        .iter()
        .find(|value| value.signal == SignalId(101))
        .unwrap();
    assert!((float_value.physical.unwrap() - 1.5).abs() < 1e-9);
}

#[test]
fn mux_selector_gates_the_dynamic_part() {
    let mut comm = Comm::default();
    comm.clusters.insert(
        ClusterId(1),
        Cluster {
            id: ClusterId(1),
            kind: ClusterKind::Can,
            name: "CAN1".to_string(),
            aliases: Vec::new(),
            description: String::new(),
            sources: Vec::new(),
            networks: vec![NetworkId(1)],
        },
    );
    comm.networks.insert(
        NetworkId(1),
        Network {
            id: NetworkId(1),
            cluster: ClusterId(1),
            name: "CAN1".to_string(),
            params: NetworkParams::Can(CanParams::default()),
        },
    );
    let mut mux = Pdu {
        id: PduId(30),
        name: "Mux".to_string(),
        length: 8,
        kind: PduKind::Multiplexed,
        header_type: ContainerHeaderType::Short,
        cycle_us: None,
        selector: None,
        secured: None,
        transformation: None,
        e2e: None,
    };
    mux.selector = Some(SelectorField {
        start_bit: 0,
        length: 8,
        byte_order: ByteOrder::LittleEndian,
        signal: Some(SignalId(101)),
    });
    comm.pdus.insert(PduId(30), mux);
    comm.pdus.insert(
        PduId(10),
        Pdu {
            id: PduId(10),
            name: "P10".to_string(),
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
    let mut selector = signal(101, 0, 8);
    selector.pdu = PduId(30);
    add_signal(&mut comm, selector);
    let mut part = signal(100, 8, 8);
    part.pdu = PduId(10);
    add_signal(&mut comm, part);
    comm.multiplexed_parts.insert(
        MappingId(30),
        MultiplexedPduPart {
            id: MappingId(30),
            mux: PduId(30),
            part: PduId(10),
            selector_code: Some(2),
            initial: false,
        },
    );
    comm.frame_pdu_mappings.insert(
        MappingId(1),
        FramePduMapping {
            id: MappingId(1),
            frame: FrameId(1),
            pdu: PduId(30),
            start_bit: 0,
            byte_order: ByteOrder::LittleEndian,
        },
    );
    comm.frames.insert(
        FrameId(1),
        Frame {
            id: FrameId(1),
            cluster: ClusterId(1),
            network: NetworkId(1),
            name: "F1".to_string(),
            length: 8,
            address: FrameAddress::Can {
                id: 0x100,
                extended: false,
                fd: false,
            },
            timing: FrameTiming::default(),
            comment: String::new(),
            ethernet: None,
            pdu_mappings: vec![MappingId(1)],
        },
    );
    let plan = plan(&comm);
    let matching = decode_payload(&comm, &plan, &[2, 0x55, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        matching
            .iter()
            .find(|value| value.signal == SignalId(100))
            .unwrap()
            .raw,
        0x55
    );
    let other = decode_payload(&comm, &plan, &[1, 0x55, 0, 0, 0, 0, 0, 0]);
    assert!(other.iter().all(|value| value.signal != SignalId(100)));
}

#[test]
fn a_container_child_is_gated_by_the_header_id() {
    let mut comm = base_comm();
    add_signal(&mut comm, signal(100, 0, 16));
    comm.pdus.insert(
        PduId(20),
        Pdu {
            id: PduId(20),
            name: "Container".to_string(),
            length: 8,
            kind: PduKind::Container,
            header_type: ContainerHeaderType::Short,
            cycle_us: None,
            selector: None,
            secured: None,
            transformation: None,
            e2e: None,
        },
    );
    comm.contained_pdu_mappings.insert(
        MappingId(20),
        ContainedPduMapping {
            id: MappingId(20),
            container: PduId(20),
            pdu: PduId(10),
            header_id: 1,
            offset: 4,
        },
    );
    comm.frame_pdu_mappings.insert(
        MappingId(1),
        FramePduMapping {
            id: MappingId(1),
            frame: FrameId(1),
            pdu: PduId(20),
            start_bit: 0,
            byte_order: ByteOrder::LittleEndian,
        },
    );
    let plan = plan(&comm);
    let matching = decode_payload(&comm, &plan, &[0, 0, 1, 4, 0x34, 0x12, 0, 0]);
    assert_eq!(
        matching
            .iter()
            .find(|value| value.signal == SignalId(100))
            .unwrap()
            .raw,
        0x1234
    );
    let other = decode_payload(&comm, &plan, &[0, 0, 2, 4, 0x34, 0x12, 0, 0]);
    assert!(
        other.iter().all(|value| value.signal != SignalId(100)),
        "a header naming another contained PDU hides this one"
    );
    let truncated = decode_payload(&comm, &plan, &[0, 0, 1, 1, 0x34, 0x12, 0, 0]);
    assert!(
        truncated.iter().all(|value| value.signal != SignalId(100)),
        "a header length that does not reach the signal hides it too"
    );

    let mut payload = [0, 0, 2, 4, 0, 0, 0, 0];
    assert_eq!(
        encode_payload(
            &comm,
            &plan,
            &[(SignalId(100), 0x1234u16 as f64)],
            &mut payload
        ),
        0,
        "writing a child the frame does not carry is not an error, it is nothing"
    );
    let mut payload = [0, 0, 1, 4, 0, 0, 0, 0];
    assert_eq!(
        encode_payload(
            &comm,
            &plan,
            &[(SignalId(100), 0x1234u16 as f64)],
            &mut payload
        ),
        1
    );
    assert_eq!(&payload[4..6], &[0x34, 0x12]);
}

#[test]
fn a_linear_transformation_maps_the_application_value_both_ways() {
    let mut comm = base_comm();
    comm.transformations.insert(
        TransformationId(1),
        Transformation {
            id: TransformationId(1),
            name: "T1".to_string(),
            kind: TransformationKind::Linear {
                scale: 2.0,
                offset: -10.0,
            },
        },
    );
    let mut speed = signal(100, 0, 16);
    speed.transformation = Some(TransformationId(1));
    add_signal(&mut comm, speed);
    let plan = plan(&comm);
    let decoded = decode_payload(&comm, &plan, &[0, 5, 0, 0, 0, 0, 0, 0]);
    assert_eq!(decoded[0].physical.unwrap(), 0.0, "app = 2 * net - 10");
    assert_eq!(decoded[0].raw, 5, "the wire value is still reported raw");

    let mut payload = [0u8; 8];
    assert_eq!(
        encode_payload(&comm, &plan, &[(SignalId(100), 10.0)], &mut payload),
        1
    );
    assert_eq!(payload[1], 10, "net = (app + 10) / 2");
}

#[test]
fn a_text_table_transformation_is_flagged_and_left_raw() {
    let mut comm = base_comm();
    comm.transformations.insert(
        TransformationId(1),
        Transformation {
            id: TransformationId(1),
            name: "T1".to_string(),
            kind: TransformationKind::TextTable {
                values: vec![(0, "off".to_string())],
            },
        },
    );
    let mut speed = signal(100, 0, 16);
    speed.transformation = Some(TransformationId(1));
    add_signal(&mut comm, speed);
    let (plan, issues) = build_decode_plan(&comm, comm.frames.get(&FrameId(1)).unwrap(), 1);
    assert!(
        issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnsupportedTransformation),
        "the unsupported kind is reported: {issues:?}"
    );
    assert!(plan.reads[0].transform.is_none());
}

/// An update indication bit gates the value on decode and is set by encode:
/// a frame that did not mark the signal as updated carries no new value.
#[test]
fn shared_signal_uses_the_layout_of_each_pdu_mapping() {
    let mut comm = base_comm();
    let mut shared = signal(1, 0, 8);
    shared.byte_order = ByteOrder::BigEndian;
    add_signal(&mut comm, shared);
    let mut other = comm.pdus.get(&PduId(10)).expect("base pdu").clone();
    other.id = PduId(11);
    other.name = "P11".to_string();
    comm.pdus.insert(other.id, other);
    comm.signal_pdu_mappings.insert(
        MappingId(2),
        SignalPduMapping {
            id: MappingId(2),
            signal: SignalId(1),
            pdu: PduId(11),
            start_bit: 8,
            byte_order: ByteOrder::LittleEndian,
            update_bit: None,
        },
    );

    let first = comm.signal_layouts_in_pdu(PduId(10));
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, 0);
    assert_eq!(first[0].2, ByteOrder::BigEndian);
    let second = comm.signal_layouts_in_pdu(PduId(11));
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].1, 8);
    assert_eq!(second[0].2, ByteOrder::LittleEndian);
}

#[test]
fn update_bit_gates_decoding_and_is_set_by_encoding() {
    let mut comm = base_comm();
    let mut speed = signal(1, 0, 8);
    speed.update_bit = Some(8);
    add_signal(&mut comm, speed);
    let plan = plan(&comm);

    let stale = decode_payload(&comm, &plan, &[0, 0x11, 0, 0, 0, 0, 0, 0]);
    assert!(stale.is_empty(), "the update bit is clear");
    let fresh = decode_payload(&comm, &plan, &[0, 0x11, 1, 0, 0, 0, 0, 0]);
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].raw, 0x11);

    let mut payload = [0u8; 8];
    assert_eq!(
        encode_payload(&comm, &plan, &[(SignalId(1), 34.0)], &mut payload),
        1
    );
    assert_eq!(payload[2] & 1, 1, "encode marks the signal as updated");
}

// ---- advanced-feature performance ----
//
// Advanced-feature performance probes want a number for each structure, not
// just a passing test. Run with:
// `cargo test --release perf_advanced_feature_paths -- --ignored --nocapture`

fn measure(label: &str, iterations: u32, mut run: impl FnMut()) {
    for _ in 0..iterations / 10 {
        run();
    }
    let mut batches = Vec::with_capacity(25);
    for _ in 0..25 {
        let start = std::time::Instant::now();
        for _ in 0..iterations {
            run();
        }
        batches.push(start.elapsed().as_nanos() as f64 / f64::from(iterations));
    }
    batches.sort_by(f64::total_cmp);
    let p50 = batches[batches.len() / 2];
    let p99 = batches[batches.len() * 99 / 100];
    println!("{label}: p50 {p50:.1} ns/op, p99 {p99:.1} ns/op");
}

fn mux_fixture() -> (Comm, DecodePlan) {
    let mut comm = base_comm();
    let mut mux = comm.pdus.get(&PduId(10)).expect("base pdu").clone();
    mux.id = PduId(30);
    mux.kind = PduKind::Multiplexed;
    mux.selector = Some(SelectorField {
        start_bit: 0,
        length: 8,
        byte_order: ByteOrder::LittleEndian,
        signal: Some(SignalId(101)),
    });
    comm.pdus.insert(PduId(30), mux);
    let mut selector = signal(101, 0, 8);
    selector.pdu = PduId(30);
    add_signal(&mut comm, selector);
    let mut part = signal(100, 8, 8);
    part.pdu = PduId(10);
    add_signal(&mut comm, part);
    comm.multiplexed_parts.insert(
        MappingId(30),
        MultiplexedPduPart {
            id: MappingId(30),
            mux: PduId(30),
            part: PduId(10),
            selector_code: Some(2),
            initial: false,
        },
    );
    comm.frame_pdu_mappings.insert(
        MappingId(1),
        FramePduMapping {
            id: MappingId(1),
            frame: FrameId(1),
            pdu: PduId(30),
            start_bit: 0,
            byte_order: ByteOrder::LittleEndian,
        },
    );
    let plan = plan(&comm);
    (comm, plan)
}

fn container_fixture() -> (Comm, DecodePlan) {
    let mut comm = base_comm();
    add_signal(&mut comm, signal(100, 0, 16));
    comm.pdus.insert(
        PduId(20),
        Pdu {
            id: PduId(20),
            name: "Container".to_string(),
            length: 8,
            kind: PduKind::Container,
            header_type: ContainerHeaderType::Short,
            cycle_us: None,
            selector: None,
            secured: None,
            transformation: None,
            e2e: None,
        },
    );
    comm.contained_pdu_mappings.insert(
        MappingId(20),
        ContainedPduMapping {
            id: MappingId(20),
            container: PduId(20),
            pdu: PduId(10),
            header_id: 1,
            offset: 4,
        },
    );
    comm.frame_pdu_mappings.insert(
        MappingId(1),
        FramePduMapping {
            id: MappingId(1),
            frame: FrameId(1),
            pdu: PduId(20),
            start_bit: 0,
            byte_order: ByteOrder::LittleEndian,
        },
    );
    let plan = plan(&comm);
    (comm, plan)
}

#[test]
#[ignore = "measurement probe"]
fn perf_advanced_feature_paths() {
    const FRAMES: u32 = 20_000;

    let mut plain = base_comm();
    let mut speed = signal(100, 0, 16);
    speed.factor = 0.1;
    add_signal(&mut plain, speed);
    let plain_plan = plan(&plain);
    let plain_payload = [0x34, 0x12, 0, 0, 0, 0, 0, 0];
    measure("plain decode", FRAMES, || {
        std::hint::black_box(decode_payload(&plain, &plain_plan, &plain_payload));
    });

    let (mux, mux_plan) = mux_fixture();
    let mux_payload = [2, 0x55, 0, 0, 0, 0, 0, 0];
    measure("mux decode", FRAMES, || {
        std::hint::black_box(decode_payload(&mux, &mux_plan, &mux_payload));
    });

    let (container, container_plan) = container_fixture();
    let container_payload = [0, 0, 1, 4, 0x34, 0x12, 0, 0];
    measure("container decode", FRAMES, || {
        std::hint::black_box(decode_payload(
            &container,
            &container_plan,
            &container_payload,
        ));
    });

    let mut transformed = base_comm();
    transformed.transformations.insert(
        TransformationId(1),
        Transformation {
            id: TransformationId(1),
            name: "T1".to_string(),
            kind: TransformationKind::Linear {
                scale: 2.0,
                offset: -10.0,
            },
        },
    );
    let mut speed = signal(100, 0, 16);
    speed.transformation = Some(TransformationId(1));
    add_signal(&mut transformed, speed);
    let transform_plan = plan(&transformed);
    let transform_payload = [0, 5, 0, 0, 0, 0, 0, 0];
    measure("linear transformation decode", FRAMES, || {
        std::hint::black_box(decode_payload(
            &transformed,
            &transform_plan,
            &transform_payload,
        ));
    });

    let mut e2e_plan = plain_plan.clone();
    e2e_plan.e2e.push(E2ePlan {
        profile: 1,
        counter_bit_offset: 0,
        counter_bits: 4,
        data_id: Some(291),
        crc_bit_offset: Some(8),
        crc_bits: Some(8),
    });
    measure("E2E counter read", FRAMES, || {
        std::hint::black_box(decode_e2e(&e2e_plan, &plain_payload));
    });

    // SecOC's own cost is at plan time: header/area/authenticator bounds are
    // checked once, and the frame still decodes through its inner PDU plan.
    let mut secured = base_comm();
    add_signal(&mut secured, signal(100, 0, 16));
    secured.pdus.insert(
        PduId(40),
        Pdu {
            id: PduId(40),
            name: "Secured".to_string(),
            length: 16,
            kind: PduKind::Secured,
            header_type: ContainerHeaderType::Short,
            cycle_us: None,
            selector: None,
            secured: Some(SecuredPduMeta {
                header: SecuredPduHeader::Header16,
                payload: Some(PduId(10)),
                data_id: Some(291),
                freshness_value_id: None,
                secured_area: Some((0, 64)),
                auth_info_length: Some(4),
                verification: SecVerification::default(),
            }),
            transformation: None,
            e2e: None,
        },
    );
    secured.frames.get_mut(&FrameId(1)).unwrap().length = 16;
    secured.frame_pdu_mappings.insert(
        MappingId(1),
        FramePduMapping {
            id: MappingId(1),
            frame: FrameId(1),
            pdu: PduId(40),
            start_bit: 0,
            byte_order: ByteOrder::LittleEndian,
        },
    );
    let frame = secured.frames.get(&FrameId(1)).expect("frame").clone();
    measure("SecOC plan build", FRAMES / 10, || {
        std::hint::black_box(build_decode_plan(&secured, &frame, 1));
    });
}
