//! Synthetic FlexRay test descriptions.
//!
//! These replace the vendor demo files the tests used to carry. Everything
//! here is authored for this repository: no Vector/DaVinci export is copied or
//! derived. The shapes are deliberately close to a real export (ECU/PDU groups,
//! frame ports, a repeated slot, a PDU at a bit offset) so the parser tests keep
//! exercising the same code paths.

use std::fmt::Write;

struct FrameSpec {
    slot: u16,
    base: u8,
    repetition: u8,
    length: u8,
    pdu: Option<(&'static str, u32)>,
}

fn frame_name(spec: &FrameSpec) -> String {
    format!("Frame_{}_{}_{}", spec.slot, spec.base, spec.repetition)
}

/// 48 scheduled frames: the four named cases the tests assert, a six-frame
/// repeated slot, a four-frame repeated slot, and enough ordinary frames to
/// keep the parser's "one frame per triggering" path busy.
fn schedule() -> Vec<FrameSpec> {
    let mut frames = vec![
        FrameSpec {
            slot: 13,
            base: 0,
            repetition: 2,
            length: 13,
            pdu: Some(("CarPdu", 7)),
        },
        FrameSpec {
            slot: 25,
            base: 0,
            repetition: 2,
            length: 26,
            pdu: Some(("EngineData", 71)),
        },
        FrameSpec {
            slot: 26,
            base: 0,
            repetition: 2,
            length: 13,
            pdu: Some(("BackLightInfo", 0)),
        },
        FrameSpec {
            slot: 16,
            base: 0,
            repetition: 2,
            length: 13,
            pdu: Some(("Pdu_0", 0)),
        },
    ];
    for base in 0..6 {
        frames.push(FrameSpec {
            slot: 71,
            base,
            repetition: 8,
            length: 8,
            pdu: None,
        });
    }
    for base in 0..4 {
        frames.push(FrameSpec {
            slot: 141,
            base,
            repetition: 4,
            length: 8,
            pdu: None,
        });
    }
    for slot in 27..=34u16 {
        frames.push(FrameSpec {
            slot,
            base: 0,
            repetition: 2,
            length: 8,
            pdu: Some(("Pdu_0", 0)),
        });
    }
    for slot in 35..=54u16 {
        let pdu = match slot {
            35 => "Pdu_1",
            36 => "Pdu_2",
            37 => "Pdu_3",
            38 => "Pdu_4",
            39 => "Pdu_5",
            40 => "Pdu_6",
            41 => "Pdu_7",
            42 => "Pdu_8",
            43 => "Pdu_9",
            44 => "Pdu_10",
            45 => "Pdu_11",
            46 => "Pdu_12",
            47 => "Pdu_13",
            48 => "Pdu_14",
            49 => "Pdu_15",
            50 => "Pdu_16",
            51 => "Pdu_17",
            52 => "Pdu_18",
            53 => "Pdu_19",
            _ => "Pdu_20",
        };
        frames.push(FrameSpec {
            slot,
            base: 0,
            repetition: 2,
            length: 8,
            pdu: Some((pdu, 0)),
        });
    }
    for slot in 55..=60u16 {
        frames.push(FrameSpec {
            slot,
            base: 0,
            repetition: 2,
            length: 8,
            pdu: None,
        });
    }
    assert_eq!(frames.len(), 48);
    frames
}

fn push_ecu(xml: &mut String, name: &str, group: Option<&str>, outbound: bool) {
    let _ = write!(xml, r#"<ECU-INSTANCE><SHORT-NAME>{name}</SHORT-NAME>"#);
    if let Some(group) = group {
        let _ = write!(
            xml,
            r#"<ASSOCIATED-COM-I-PDU-GROUP-REFS>
 <ASSOCIATED-COM-I-PDU-GROUP-REF DEST="I-SIGNAL-I-PDU-GROUP">/Matrix/PduGroups/{group}</ASSOCIATED-COM-I-PDU-GROUP-REF>
</ASSOCIATED-COM-I-PDU-GROUP-REFS>"#
        );
    }
    let direction = if outbound { "OUT" } else { "IN" };
    let _ = write!(
        xml,
        r#"<CONNECTORS><FLEXRAY-COMMUNICATION-CONNECTOR><SHORT-NAME>{name}_FR</SHORT-NAME>
<ECU-COMM-PORT-INSTANCES><FRAME-PORT><SHORT-NAME>{name}_FramePort</SHORT-NAME>
<COMMUNICATION-DIRECTION>{direction}</COMMUNICATION-DIRECTION></FRAME-PORT></ECU-COMM-PORT-INSTANCES>
</FLEXRAY-COMMUNICATION-CONNECTOR></CONNECTORS></ECU-INSTANCE>"#
    );
}

fn push_pdu(
    xml: &mut String,
    name: &str,
    length: u32,
    signals: &[(&str, u32, u32, bool)],
    timing: Option<f64>,
) {
    let _ = write!(
        xml,
        "<I-SIGNAL-I-PDU><SHORT-NAME>{name}</SHORT-NAME><LENGTH>{length}</LENGTH>"
    );
    for (signal, start, bits, big_endian) in signals {
        let order = if *big_endian {
            "MOST-SIGNIFICANT-BYTE-FIRST"
        } else {
            "LEAST-SIGNIFICANT-BYTE-FIRST"
        };
        let _ = write!(
            xml,
            r#"<I-SIGNAL-TO-I-PDU-MAPPING><SHORT-NAME>{name}_{signal}_map</SHORT-NAME>
<START-POSITION>{start}</START-POSITION><LENGTH>{bits}</LENGTH>
<PACKING-BYTE-ORDER>{order}</PACKING-BYTE-ORDER>
<I-SIGNAL-REF DEST="I-SIGNAL">/Matrix/Signals/{signal}</I-SIGNAL-REF>
</I-SIGNAL-TO-I-PDU-MAPPING>"#
        );
    }
    if let Some(seconds) = timing {
        let _ = write!(
            xml,
            r#"<I-PDU-TIMING-SPECIFICATIONS><I-PDU-TIMING><TRANSMISSION-MODE-DECLARATION>
<TRANSMISSION-MODE-TRUE-TIMING><CYCLIC-TIMING><TIME-PERIOD><VALUE>{seconds}</VALUE></TIME-PERIOD></CYCLIC-TIMING></TRANSMISSION-MODE-TRUE-TIMING>
</TRANSMISSION-MODE-DECLARATION></I-PDU-TIMING></I-PDU-TIMING-SPECIFICATIONS>"#
        );
    }
    xml.push_str("</I-SIGNAL-I-PDU>");
}

fn push_signal(xml: &mut String, name: &str, bits: u32, compu: Option<&str>) {
    let _ = write!(
        xml,
        "<I-SIGNAL><SHORT-NAME>{name}</SHORT-NAME><LENGTH>{bits}</LENGTH>"
    );
    if let Some(compu) = compu {
        let _ = write!(
            xml,
            r#"<NETWORK-REPRESENTATION-PROPS><SW-DATA-DEF-PROPS-VARIANTS><SW-DATA-DEF-PROPS-CONDITIONAL>
<COMPU-METHOD-REF DEST="COMPU-METHOD">/Matrix/Compu/{compu}</COMPU-METHOD-REF>
</SW-DATA-DEF-PROPS-CONDITIONAL></SW-DATA-DEF-PROPS-VARIANTS></NETWORK-REPRESENTATION-PROPS>"#
        );
    }
    xml.push_str("</I-SIGNAL>");
}

fn push_compu(
    xml: &mut String,
    name: &str,
    factor: f64,
    offset: f64,
    min: f64,
    max: f64,
    unit: &str,
) {
    let _ = write!(
        xml,
        r#"<COMPU-METHOD><SHORT-NAME>{name}</SHORT-NAME><COMPU-INTERNAL-TO-PHYS><COMPU-SCALES><COMPU-SCALE>
<COMPU-RATIONAL-COEFFS><COMPU-NUMERATOR><V>{offset}</V><V>{factor}</V></COMPU-NUMERATOR>
<COMPU-DENOMINATOR><V>1</V></COMPU-DENOMINATOR></COMPU-RATIONAL-COEFFS>
<LOWER-LIMIT>{min}</LOWER-LIMIT><UPPER-LIMIT>{max}</UPPER-LIMIT>
</COMPU-SCALE></COMPU-SCALES></COMPU-INTERNAL-TO-PHYS>"#
    );
    if !unit.is_empty() {
        let _ = write!(
            xml,
            r#"<UNIT-REF DEST="UNIT">/Matrix/Units/{unit}</UNIT-REF>"#
        );
    }
    xml.push_str("</COMPU-METHOD>");
}

/// The ARXML fixture used by the FlexRay parser and app tests. It carries a
/// GBK comment so the UTF-8 -> GBK fallback is exercised by a real file read.
pub(crate) fn arxml_bytes() -> Vec<u8> {
    let xml = arxml();
    let marker = "<!-- @@GBK@@ -->";
    let (before, after) = xml
        .split_once(marker)
        .expect("the synthetic ARXML keeps its encoding marker");
    let mut bytes = before.as_bytes().to_vec();
    bytes.extend_from_slice(&[0xCE, 0xC2, 0xB6, 0xC8]); // 温度 in GBK
    bytes.extend_from_slice(after.as_bytes());
    bytes
}

fn arxml() -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<AUTOSAR xmlns="http://autosar.org/schema/r4.0">
<AR-PACKAGES>
<AR-PACKAGE><SHORT-NAME>ECU</SHORT-NAME><ELEMENTS>
"#,
    );
    push_ecu(&mut xml, "BSC", Some("BSC_Tx"), true);
    push_ecu(&mut xml, "BLU", Some("BLU_Rx"), false);
    for name in ["Engine", "Dashboard", "GearBox", "ABS"] {
        push_ecu(&mut xml, name, None, true);
    }
    xml.push_str("</ELEMENTS></AR-PACKAGE>\n");

    // Frames.
    xml.push_str("<AR-PACKAGE><SHORT-NAME>Frames</SHORT-NAME><ELEMENTS>\n");
    for spec in schedule() {
        let name = frame_name(&spec);
        let _ = write!(
            xml,
            "<FLEXRAY-FRAME><SHORT-NAME>{name}</SHORT-NAME><FRAME-LENGTH>{}</FRAME-LENGTH>",
            spec.length
        );
        if let Some((pdu, start)) = spec.pdu {
            let _ = write!(
                xml,
                r#"<PDU-TO-FRAME-MAPPING><SHORT-NAME>{name}_map</SHORT-NAME>
<START-POSITION>{start}</START-POSITION><PDU-REF DEST="I-SIGNAL-I-PDU">/Matrix/Pdus/{pdu}</PDU-REF>
</PDU-TO-FRAME-MAPPING>"#
            );
        }
        xml.push_str("</FLEXRAY-FRAME>\n");
    }
    xml.push_str("</ELEMENTS></AR-PACKAGE>\n");

    // PDUs: 24 total. Every one is mapped by at least one frame.
    xml.push_str("<AR-PACKAGE><SHORT-NAME>Pdus</SHORT-NAME><ELEMENTS>\n");
    push_pdu(
        &mut xml,
        "CarPdu",
        8,
        &[("CarSpeed", 7, 16, true), ("Gear", 23, 3, false)],
        None,
    );
    push_pdu(
        &mut xml,
        "EngineData",
        16,
        &[
            ("EngSpeed", 0, 16, false),
            ("EngTemp", 16, 8, false),
            ("ThrottlePos", 24, 8, false),
        ],
        Some(0.01),
    );
    push_pdu(
        &mut xml,
        "BackLightInfo",
        8,
        &[("BackLight", 0, 1, false)],
        None,
    );
    for index in 0..=20 {
        let name = format!("Pdu_{index}");
        let signal = format!("PduSignal_{index}");
        push_pdu(&mut xml, &name, 4, &[(&signal, 0, 8, false)], None);
    }
    xml.push_str("</ELEMENTS></AR-PACKAGE>\n");

    // Signals and compu methods.
    xml.push_str("<AR-PACKAGE><SHORT-NAME>Signals</SHORT-NAME><ELEMENTS>\n");
    push_signal(&mut xml, "CarSpeed", 16, Some("CM_CarSpeed"));
    // A SYSTEM-SIGNAL with the same name must not shrink the I-SIGNAL.
    xml.push_str("<SYSTEM-SIGNAL><SHORT-NAME>CarSpeed</SHORT-NAME></SYSTEM-SIGNAL>\n");
    push_signal(&mut xml, "Gear", 3, Some("CM_Gear"));
    push_signal(&mut xml, "EngSpeed", 16, Some("CM_EngSpeed"));
    push_signal(&mut xml, "EngTemp", 8, Some("CM_EngTemp"));
    push_signal(&mut xml, "ThrottlePos", 8, Some("CM_Throttle"));
    push_signal(&mut xml, "BackLight", 1, Some("CM_BackLight"));
    for index in 0..=20 {
        let signal = format!("PduSignal_{index}");
        push_signal(&mut xml, &signal, 8, Some("CM_Generic"));
    }
    xml.push_str("</ELEMENTS></AR-PACKAGE>\n");

    xml.push_str("<AR-PACKAGE><SHORT-NAME>Compu</SHORT-NAME><ELEMENTS>\n");
    push_compu(&mut xml, "CM_CarSpeed", 0.5, 0.0, 0.0, 600.0, "kmh");
    push_compu(&mut xml, "CM_Gear", 1.0, 0.0, 0.0, 7.0, "");
    push_compu(&mut xml, "CM_EngSpeed", 0.1, 0.0, 0.0, 80_000.0, "rpm");
    push_compu(&mut xml, "CM_EngTemp", 1.0, -50.0, 0.0, 255.0, "degc");
    push_compu(&mut xml, "CM_Throttle", 0.4, 0.0, 0.0, 250.0, "pct");
    push_compu(&mut xml, "CM_BackLight", 1.0, 0.0, 0.0, 1.0, "");
    push_compu(&mut xml, "CM_Generic", 1.0, 0.0, 0.0, 255.0, "");
    xml.push_str("</ELEMENTS></AR-PACKAGE>\n");

    xml.push_str("<AR-PACKAGE><SHORT-NAME>Units</SHORT-NAME><ELEMENTS>\n");
    for (name, display) in [
        ("kmh", "km/h"),
        ("rpm", "rpm"),
        ("degc", "degC"),
        ("pct", "%"),
    ] {
        let _ = write!(
            xml,
            "<UNIT><SHORT-NAME>{name}</SHORT-NAME><DISPLAY-NAME>{display}</DISPLAY-NAME></UNIT>"
        );
    }
    xml.push_str("</ELEMENTS></AR-PACKAGE>\n");

    // ECU-to-PDU groups. BSC transmits BackLightInfo; BLU only listens.
    xml.push_str("<AR-PACKAGE><SHORT-NAME>PduGroups</SHORT-NAME><ELEMENTS>\n");
    xml.push_str(
        r#"<I-SIGNAL-I-PDU-GROUP><SHORT-NAME>BSC_Tx</SHORT-NAME>
<COMMUNICATION-DIRECTION>OUT</COMMUNICATION-DIRECTION>
<I-SIGNAL-I-PDU-REF DEST="I-SIGNAL-I-PDU">/Matrix/Pdus/BackLightInfo</I-SIGNAL-I-PDU-REF>
<I-SIGNAL-I-PDU-REF DEST="I-SIGNAL-I-PDU">/Matrix/Pdus/EngineData</I-SIGNAL-I-PDU-REF>
<I-SIGNAL-I-PDU-REF DEST="I-SIGNAL-I-PDU">/Matrix/Pdus/CarPdu</I-SIGNAL-I-PDU-REF>
</I-SIGNAL-I-PDU-GROUP>
<I-SIGNAL-I-PDU-GROUP><SHORT-NAME>BLU_Rx</SHORT-NAME>
<COMMUNICATION-DIRECTION>IN</COMMUNICATION-DIRECTION>
<I-SIGNAL-I-PDU-REF DEST="I-SIGNAL-I-PDU">/Matrix/Pdus/BackLightInfo</I-SIGNAL-I-PDU-REF>
<I-SIGNAL-I-PDU-REF DEST="I-SIGNAL-I-PDU">/Matrix/Pdus/EngineData</I-SIGNAL-I-PDU-REF>
<I-SIGNAL-I-PDU-REF DEST="I-SIGNAL-I-PDU">/Matrix/Pdus/CarPdu</I-SIGNAL-I-PDU-REF>
</I-SIGNAL-I-PDU-GROUP>
"#,
    );
    xml.push_str("</ELEMENTS></AR-PACKAGE>\n");

    // Cluster and schedule.
    xml.push_str(
        r#"<AR-PACKAGE><SHORT-NAME>Clusters</SHORT-NAME><ELEMENTS>
<FLEXRAY-CLUSTER><SHORT-NAME>FlexRayDemo</SHORT-NAME>
<FLEXRAY-CLUSTER-VARIANTS><FLEXRAY-CLUSTER-CONDITIONAL>
<SPEED>10000000</SPEED><CYCLE>5000</CYCLE><MACROTICK-DURATION>5.0</MACROTICK-DURATION>
<NUMBER-OF-STATIC-SLOTS>10</NUMBER-OF-STATIC-SLOTS>
<NUMBER-OF-MINISLOTS>292</NUMBER-OF-MINISLOTS>
<PAYLOAD-LENGTH-STATIC>13</PAYLOAD-LENGTH-STATIC>
<PHYSICAL-CHANNELS><FLEXRAY-PHYSICAL-CHANNEL><SHORT-NAME>ChannelA</SHORT-NAME>
"#,
    );
    for spec in schedule() {
        let name = frame_name(&spec);
        let _ = write!(
            xml,
            r#"<FLEXRAY-FRAME-TRIGGERING><SHORT-NAME>Trigger_{name}</SHORT-NAME>
<FRAME-REF DEST="FLEXRAY-FRAME">/Matrix/Frames/{name}</FRAME-REF>
<SLOT-ID>{}</SLOT-ID>
<ABSOLUTELY-SCHEDULED-TIMINGS><FLEXRAY-ABSOLUTELY-SCHEDULED-TIMING>
<COMMUNICATION-CYCLE><CYCLE-REPETITION><BASE-CYCLE>{}</BASE-CYCLE>
<CYCLE-REPETITION>CYCLE-REPETITION-{}</CYCLE-REPETITION>
</CYCLE-REPETITION></COMMUNICATION-CYCLE>
</FLEXRAY-ABSOLUTELY-SCHEDULED-TIMING></ABSOLUTELY-SCHEDULED-TIMINGS>
</FLEXRAY-FRAME-TRIGGERING>"#,
            spec.slot, spec.base, spec.repetition
        );
    }
    xml.push_str(
        r#"</FLEXRAY-PHYSICAL-CHANNEL></PHYSICAL-CHANNELS>
</FLEXRAY-CLUSTER-CONDITIONAL></FLEXRAY-CLUSTER-VARIANTS>
</FLEXRAY-CLUSTER></ELEMENTS></AR-PACKAGE>
"#,
    );

    xml.push_str("</AR-PACKAGES><!-- @@GBK@@ -->\n</AUTOSAR>\n");
    xml
}

struct FibexFrame {
    name: &'static str,
    slot: u16,
    signal: &'static str,
}

fn fibex_frames(variant: u8) -> (&'static str, Vec<FibexFrame>) {
    if variant == 0 {
        (
            "FlexRayDemoA",
            vec![
                FibexFrame {
                    name: "ABSInfo",
                    slot: 13,
                    signal: "AbsLamp",
                },
                FibexFrame {
                    name: "EngineData",
                    slot: 16,
                    signal: "EngSpeed",
                },
                FibexFrame {
                    name: "GearData",
                    slot: 25,
                    signal: "Gear",
                },
                FibexFrame {
                    name: "BrakeData",
                    slot: 26,
                    signal: "Brake",
                },
                FibexFrame {
                    name: "BodyData",
                    slot: 31,
                    signal: "Body",
                },
                FibexFrame {
                    name: "DashData",
                    slot: 32,
                    signal: "Dash",
                },
            ],
        )
    } else {
        (
            "FlexRayDemoB",
            vec![
                FibexFrame {
                    name: "FrameB13",
                    slot: 13,
                    signal: "B13",
                },
                FibexFrame {
                    name: "FrameB16",
                    slot: 16,
                    signal: "B16",
                },
                FibexFrame {
                    name: "FrameB25",
                    slot: 25,
                    signal: "B25",
                },
                FibexFrame {
                    name: "FrameB26",
                    slot: 26,
                    signal: "B26",
                },
                FibexFrame {
                    name: "FrameB31",
                    slot: 31,
                    signal: "B31",
                },
            ],
        )
    }
}

/// FIBEX 2.0.0d fixture with signal-directly-on-frame layout and no ECU
/// bindings. `variant` 0 is the six-frame file, 1 the five-frame file.
pub(crate) fn fibex(variant: u8) -> String {
    let (cluster, frames) = fibex_frames(variant);
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?>
<fx:FIBEX VERSION="2.0.0d" xmlns:fx="http://www.asam.net/xml/fbx"
 xmlns:ho="http://www.asam.net/xml" xmlns:flexray="http://www.asam.net/xml/fbx/flexray"
 xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
 xsi:schemaLocation="http://www.asam.net/xml/fbx/all http://www.asam.net/xml/fbx/2_0_0d/xsd/fibex4multiplatform.xsd">
<fx:PROJECT ID="Project_1"><ho:SHORT-NAME>FlexRayDemo</ho:SHORT-NAME></fx:PROJECT>
<fx:ELEMENTS><fx:CLUSTERS><fx:CLUSTER ID="Cluster_1">
<ho:SHORT-NAME>"#,
    );
    xml.push_str(cluster);
    xml.push_str(
        r#"</ho:SHORT-NAME><fx:SPEED>10000000</fx:SPEED><fx:CYCLE>5000</fx:CYCLE>
<fx:CHANNEL-REFS><fx:CHANNEL-REF ID-REF="Channel_A"/></fx:CHANNEL-REFS>
</fx:CLUSTER></fx:CLUSTERS>
<fx:CHANNELS><fx:CHANNEL ID="Channel_A"><ho:SHORT-NAME>ChannelA</ho:SHORT-NAME>
<fx:FRAME-TRIGGERINGS>
"#,
    );
    for (index, frame) in frames.iter().enumerate() {
        let _ = write!(
            xml,
            r#"<fx:FRAME-TRIGGERING ID="FT{index}"><fx:FRAME-REF ID-REF="F{index}"/>
<fx:SLOT-ID>{}</fx:SLOT-ID><fx:BASE-CYCLE>0</fx:BASE-CYCLE>
<fx:CYCLE-REPETITION>1</fx:CYCLE-REPETITION></fx:FRAME-TRIGGERING>"#,
            frame.slot
        );
    }
    xml.push_str("</fx:FRAME-TRIGGERINGS></fx:CHANNEL></fx:CHANNELS>\n<fx:FRAMES>\n");
    for (index, frame) in frames.iter().enumerate() {
        let _ = write!(
            xml,
            r#"<fx:FRAME ID="F{index}"><ho:SHORT-NAME>{}</ho:SHORT-NAME>
<fx:FRAME-LENGTH>8</fx:FRAME-LENGTH><fx:SIGNAL-INSTANCES><fx:SIGNAL-INSTANCE>
<fx:SIGNAL-REF ID-REF="S{index}"/><fx:BIT-POSITION>0</fx:BIT-POSITION>
</fx:SIGNAL-INSTANCE></fx:SIGNAL-INSTANCES></fx:FRAME>"#,
            frame.name
        );
    }
    xml.push_str("</fx:FRAMES>\n<fx:SIGNALS>\n");
    for (index, frame) in frames.iter().enumerate() {
        let _ = write!(
            xml,
            r#"<fx:SIGNAL ID="S{index}"><ho:SHORT-NAME>{}</ho:SHORT-NAME>
<fx:CODING-REF ID-REF="C{index}"/></fx:SIGNAL>"#,
            frame.signal
        );
    }
    xml.push_str("</fx:SIGNALS>\n<fx:CODINGS>\n");
    for index in 0..frames.len() {
        let _ = write!(
            xml,
            r#"<fx:CODING ID="C{index}"><fx:BIT-LENGTH>8</fx:BIT-LENGTH>
<fx:COMPU-METHODS><fx:COMPU-METHOD><fx:COMPU-RATIONAL-COEFFS>
<fx:COMPU-NUMERATOR><fx:V>0</fx:V><fx:V>1</fx:V></fx:COMPU-NUMERATOR>
<fx:COMPU-DENOMINATOR><fx:V>1</fx:V></fx:COMPU-DENOMINATOR>
</fx:COMPU-RATIONAL-COEFFS><fx:SCALE-CONSTR><fx:LOWER-LIMIT>0</fx:LOWER-LIMIT>
<fx:UPPER-LIMIT>255</fx:UPPER-LIMIT></fx:SCALE-CONSTR></fx:COMPU-METHOD>
</fx:COMPU-METHODS></fx:CODING>"#
        );
    }
    xml.push_str("</fx:CODINGS></fx:ELEMENTS></fx:FIBEX>\n");
    xml
}
