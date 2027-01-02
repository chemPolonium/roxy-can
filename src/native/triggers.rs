//! Native Triggers window: rule list, condition/action editor, limits and
//! `.rxtriggers` import/export.

use canvat::{
    CHOICE_GLYPH_WIDTH, Key, KeyEvent, Line, MouseButton, MouseEvent, MouseKind, Rect, ScrollState,
    Style, TableState, TextInputState, View, text_width,
};

use super::app::{Hit, MenuAction, Modal, NativeApp, Ui};
use super::form;
use super::theme::{self, Palette, st, title_style};
use crate::app::App as Session;
use crate::trigger::{TriggerAction, TriggerCmd, TriggerCond};

const KINDS: [(&str, &str); 13] = [
    ("signal", "信号越限"),
    ("id", "ID 出现"),
    ("error", "错误帧"),
    ("timeout", "周期超时"),
    ("sysvar", "系统变量"),
    ("derived", "派生信号"),
    ("fr_frame", "FlexRay 帧"),
    ("fr_signal", "FlexRay 信号"),
    ("payload", "负载匹配"),
    ("eth_flow", "Ethernet 流"),
    ("fr_timeout", "FlexRay 超时"),
    ("e2e", "E2E 异常"),
    ("someip", "SOME/IP 服务"),
];

const ACTIONS: [(&str, &str); 10] = [
    ("start_recording", "开始录制"),
    ("stop_recording", "停止录制"),
    ("send", "发送 CAN 条目"),
    ("send_fr", "发送 FlexRay 条目"),
    ("send_eth", "发送 Ethernet 帧"),
    ("send_someip", "发送 SOME/IP 消息"),
    ("clear_trace", "清空报文列表"),
    ("insert_marker", "插入标记"),
    ("set_sysvar", "设置系统变量"),
    ("script", "运行脚本动作"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TriggerInput {
    Ch,
    Bus,
    Id,
    Signal,
    Threshold,
    Slot,
    Key,
    DerivedId,
    Offset,
    Mask,
    Value,
    Vlan,
    CondMethod,
    CondType,
    SendCh,
    SendId,
    SysVarKey,
    SysVarValue,
    ScriptName,
    ScriptValue,
    SendFrame,
    SendData,
    SomeIpMethod,
    SomeIpClient,
    SomeIpSession,
    SomeIpType,
    SomeIpHost,
    SomeIpPort,
    SomeIpValues,
    CooldownMs,
    MaxFires,
    PreFrames,
    PostFrames,
    LimitPre,
    LimitPost,
    LimitCap,
}

#[derive(Clone, Debug)]
pub(super) enum TriggersAction {
    AddKindMenu,
    SetAddKind(usize),
    AddRule,
    Edit(usize),
    Copy(usize),
    Remove(usize),
    ToggleEnabled(usize, bool),
    Rearm(usize),
    RearmAll,
    Save,
    CancelDraft,
    StartInput(TriggerInput),
    CancelInput,
    KindMenu,
    SetKind(usize),
    ActionMenu,
    SetAction(usize),
    RecorderMenu,
    SetRecorder(String),
    TransportMenu,
    SetTransport(String),
    ToggleExt,
    ToggleRising,
    ApplyLimits,
    Export,
    Import,
    Close,
}

#[derive(Clone)]
pub(super) struct TriggerDraft {
    pub index: Option<usize>,
    pub kind: &'static str,
    pub action: &'static str,
    pub ch: String,
    pub bus: String,
    pub id: String,
    pub ext: bool,
    pub signal: String,
    pub threshold: String,
    pub rising: bool,
    pub slot: String,
    pub key: String,
    pub derived_id: String,
    pub offset: String,
    pub mask: String,
    pub value: String,
    pub vlan: String,
    pub cond_method: String,
    pub cond_type: String,
    pub recorder: String,
    pub send_ch: String,
    pub send_id: String,
    pub sys_var_key: String,
    pub sys_var_value: String,
    pub script_name: String,
    pub script_value: String,
    pub send_frame: String,
    pub send_data: String,
    pub someip_method: String,
    pub someip_client: String,
    pub someip_session: String,
    pub someip_type: String,
    pub transport: &'static str,
    pub someip_host: String,
    pub someip_port: String,
    pub someip_values: String,
    pub cooldown_ms: String,
    pub max_fires: String,
    pub pre_frames: String,
    pub post_frames: String,
}

impl TriggerDraft {
    fn new(kind: &'static str, app: &Session) -> Self {
        let first_can = app.snap.channels.first().map(|channel| {
            let id = channel
                .dbc
                .as_ref()
                .and_then(|db| db.order.first().copied())
                .unwrap_or((0x100, false));
            let signal = channel
                .dbc
                .as_ref()
                .and_then(|db| db.messages.get(&id))
                .and_then(|message| message.signals.first())
                .map(|signal| signal.name.clone())
                .unwrap_or_else(|| "信号".into());
            (id.0, id.1, signal)
        });
        let (id, ext, signal) = first_can.unwrap_or((0x100, false, "信号".into()));
        let first_var = app
            .snap
            .sysvars
            .first()
            .map(|view| format!("{}::{}", view.def.namespace, view.def.name))
            .unwrap_or_default();
        let first_derived = app
            .derived_defs
            .first()
            .map(|def| def.id.clone())
            .unwrap_or_default();
        Self {
            index: None,
            kind,
            action: "insert_marker",
            ch: "0".into(),
            bus: "0".into(),
            id: format!("{id:X}"),
            ext,
            signal,
            threshold: "0".into(),
            rising: true,
            slot: "1".into(),
            key: first_var,
            derived_id: first_derived,
            offset: "0".into(),
            mask: "FF".into(),
            value: "00".into(),
            vlan: String::new(),
            cond_method: String::new(),
            cond_type: String::new(),
            recorder: "0".into(),
            send_ch: "0".into(),
            send_id: "100".into(),
            sys_var_key: String::new(),
            sys_var_value: "0".into(),
            script_name: String::new(),
            script_value: String::new(),
            send_frame: String::new(),
            send_data: String::new(),
            someip_method: "0".into(),
            someip_client: "0".into(),
            someip_session: "0".into(),
            someip_type: "2".into(),
            transport: "udp",
            someip_host: "127.0.0.1".into(),
            someip_port: "30490".into(),
            someip_values: String::new(),
            cooldown_ms: "0".into(),
            max_fires: "0".into(),
            pre_frames: String::new(),
            post_frames: String::new(),
        }
    }
}

pub(super) struct TriggersModal {
    pub add_kind: usize,
    pub draft: Option<TriggerDraft>,
    pub input: Option<(TriggerInput, TextInputState)>,
    pub error: String,
    pub list_scroll: ScrollState,
    pub form_scroll: ScrollState,
    pub limits_pre: String,
    pub limits_post: String,
    pub limits_cap: String,
}

impl TriggersModal {
    pub(super) fn new(app: &Session) -> Self {
        Self {
            add_kind: 0,
            draft: None,
            input: None,
            error: String::new(),
            list_scroll: ScrollState::new(),
            form_scroll: ScrollState::new(),
            limits_pre: app.limits.pre_frames.to_string(),
            limits_post: app.limits.post_frames.to_string(),
            limits_cap: app.limits.marker_cap.to_string(),
        }
    }
}

fn kind_label(kind: &str) -> &'static str {
    KINDS
        .iter()
        .find(|(code, _)| *code == kind)
        .map(|(_, label)| *label)
        .unwrap_or("规则")
}

fn action_label(code: &str) -> &'static str {
    ACTIONS
        .iter()
        .find(|(candidate, _)| *candidate == code)
        .map(|(_, label)| *label)
        .unwrap_or("动作")
}

fn trigger_action_text(action: &TriggerAction) -> String {
    match action {
        TriggerAction::StartRecording => "开始录制".to_string(),
        TriggerAction::StopRecording => "停止录制".to_string(),
        TriggerAction::Send { id, .. } => format!("发送 0x{id:X}"),
        TriggerAction::SendFr { bus, slot } => format!("发送 FR{bus} 时隙 {slot}"),
        TriggerAction::SendEth { bus, frame, .. } => format!("发送 ETH{bus} {frame}"),
        TriggerAction::SendSomeIp {
            service, method, ..
        } => format!("发送 SOME/IP 0x{service:04X}.0x{method:04X}"),
        TriggerAction::ClearTrace => "清空报文列表".to_string(),
        TriggerAction::InsertMarker => "插入标记".to_string(),
        TriggerAction::SetSysVar { key, value } => format!("设置 {key} = {value}"),
        TriggerAction::RunScript { name, .. } => format!("运行 \"{name}\""),
    }
}

fn parse_hex(text: &str) -> u32 {
    u32::from_str_radix(
        text.trim()
            .trim_start_matches("0x")
            .trim_start_matches("0X"),
        16,
    )
    .unwrap_or(0)
}

fn parse_dec(text: &str) -> f64 {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

fn parse_count(text: &str) -> u32 {
    parse_dec(text).max(0.0).round().min(u32::MAX as f64) as u32
}

fn draft_of(index: usize, trigger: &crate::trigger::Trigger) -> TriggerDraft {
    let base = |kind: &'static str| TriggerDraft::new_for_edit(index, kind);
    let mut draft = match &trigger.cond {
        TriggerCond::SignalCross {
            ch,
            id,
            ext,
            signal,
            threshold,
            rising,
        } => {
            let mut d = base("signal");
            d.ch = ch.to_string();
            d.id = format!("{id:X}");
            d.ext = *ext;
            d.signal = signal.clone();
            d.threshold = super::app::fmt_num(*threshold);
            d.rising = *rising;
            d
        }
        TriggerCond::IdPresent { ch, id } => {
            let mut d = base("id");
            d.ch = ch.to_string();
            d.id = format!("{id:X}");
            d
        }
        TriggerCond::ErrorFrame { ch } => {
            let mut d = base("error");
            d.ch = ch.to_string();
            d
        }
        TriggerCond::CycleTimeout { ch, id } => {
            let mut d = base("timeout");
            d.ch = ch.to_string();
            d.id = format!("{id:X}");
            d
        }
        TriggerCond::FrFramePresent { bus, slot } => {
            let mut d = base("fr_frame");
            d.bus = bus.to_string();
            d.slot = slot.to_string();
            d
        }
        TriggerCond::FrSignalCross {
            bus,
            slot,
            signal,
            threshold,
            rising,
        } => {
            let mut d = base("fr_signal");
            d.bus = bus.to_string();
            d.slot = slot.to_string();
            d.signal = signal.clone();
            d.threshold = super::app::fmt_num(*threshold);
            d.rising = *rising;
            d
        }
        TriggerCond::PayloadMatch {
            ch,
            id,
            ext,
            offset,
            mask,
            value,
        } => {
            let mut d = base("payload");
            d.ch = ch.to_string();
            d.id = format!("{id:X}");
            d.ext = *ext;
            d.offset = offset.to_string();
            d.mask = format!("{mask:02X}");
            d.value = format!("{value:02X}");
            d
        }
        TriggerCond::EthFlow {
            bus,
            ethertype,
            vlan,
        } => {
            let mut d = base("eth_flow");
            d.bus = bus.to_string();
            d.id = format!("{ethertype:X}");
            d.vlan = vlan.map(|v| v.to_string()).unwrap_or_default();
            d
        }
        TriggerCond::FrTimeout { bus, slot } => {
            let mut d = base("fr_timeout");
            d.bus = bus.to_string();
            d.slot = slot.to_string();
            d
        }
        TriggerCond::E2eIssue { ch, id, ext } => {
            let mut d = base("e2e");
            d.ch = ch.to_string();
            d.id = format!("{id:X}");
            d.ext = *ext;
            d
        }
        TriggerCond::SysVar {
            key,
            threshold,
            rising,
        } => {
            let mut d = base("sysvar");
            d.key = key.clone();
            d.threshold = super::app::fmt_num(*threshold);
            d.rising = *rising;
            d
        }
        TriggerCond::DerivedSignal {
            id,
            threshold,
            rising,
        } => {
            let mut d = base("derived");
            d.derived_id = id.clone();
            d.threshold = super::app::fmt_num(*threshold);
            d.rising = *rising;
            d
        }
        TriggerCond::SomeIp {
            bus,
            service,
            method,
            message_type,
        } => {
            let mut d = base("someip");
            d.bus = bus.to_string();
            d.id = format!("{service:X}");
            d.cond_method = method.map(|m| format!("{m:X}")).unwrap_or_default();
            d.cond_type = message_type.map(|t| format!("{t:X}")).unwrap_or_default();
            d
        }
    };
    draft.action = trigger.action.kind();
    draft.recorder = trigger.recorder.to_string();
    draft.cooldown_ms = (trigger.cooldown_us / 1000).to_string();
    draft.max_fires = trigger.max_fires.to_string();
    draft.pre_frames = trigger
        .pre_frames
        .map(|n| n.to_string())
        .unwrap_or_default();
    draft.post_frames = trigger
        .post_frames
        .map(|n| n.to_string())
        .unwrap_or_default();
    match &trigger.action {
        TriggerAction::Send { ch, id } => {
            draft.send_ch = ch.to_string();
            draft.send_id = format!("{id:X}");
        }
        TriggerAction::SendFr { bus, slot } => {
            draft.send_ch = bus.to_string();
            draft.send_id = slot.to_string();
        }
        TriggerAction::SendEth { bus, frame, data } => {
            draft.send_ch = bus.to_string();
            draft.send_frame = frame.clone();
            draft.send_data = crate::generator::hex_of(data);
        }
        TriggerAction::SendSomeIp {
            bus,
            service,
            method,
            client,
            session,
            message_type,
            data,
            values,
            transport,
            host,
            port,
        } => {
            draft.send_ch = bus.to_string();
            draft.send_id = service.to_string();
            draft.someip_method = format!("{method:X}");
            draft.someip_client = format!("{client:X}");
            draft.someip_session = format!("{session:X}");
            draft.someip_type = format!("{message_type:X}");
            draft.transport = if transport.eq_ignore_ascii_case("tcp") {
                "tcp"
            } else {
                "udp"
            };
            draft.someip_host = host.clone();
            draft.someip_port = port.to_string();
            draft.send_data = crate::generator::hex_of(data);
            draft.someip_values = values
                .iter()
                .map(|(name, value)| format!("{name}={}", super::app::fmt_num(*value)))
                .collect::<Vec<_>>()
                .join("; ");
        }
        TriggerAction::SetSysVar { key, value } => {
            draft.sys_var_key = key.clone();
            draft.sys_var_value = super::app::fmt_num(*value);
        }
        TriggerAction::RunScript { name, value } => {
            draft.script_name = name.clone();
            draft.script_value = value.map(super::app::fmt_num).unwrap_or_default();
        }
        TriggerAction::StartRecording
        | TriggerAction::StopRecording
        | TriggerAction::ClearTrace
        | TriggerAction::InsertMarker => {}
    }
    draft
}

impl TriggerDraft {
    fn new_for_edit(index: usize, kind: &'static str) -> Self {
        let mut d = Self {
            index: Some(index),
            kind,
            action: "insert_marker",
            ch: "0".into(),
            bus: "0".into(),
            id: "100".into(),
            ext: false,
            signal: String::new(),
            threshold: "0".into(),
            rising: true,
            slot: "1".into(),
            key: String::new(),
            derived_id: String::new(),
            offset: "0".into(),
            mask: "FF".into(),
            value: "00".into(),
            vlan: String::new(),
            cond_method: String::new(),
            cond_type: String::new(),
            recorder: "0".into(),
            send_ch: "0".into(),
            send_id: "100".into(),
            sys_var_key: String::new(),
            sys_var_value: "0".into(),
            script_name: String::new(),
            script_value: String::new(),
            send_frame: String::new(),
            send_data: String::new(),
            someip_method: "0".into(),
            someip_client: "0".into(),
            someip_session: "0".into(),
            someip_type: "2".into(),
            transport: "udp",
            someip_host: "127.0.0.1".into(),
            someip_port: "30490".into(),
            someip_values: String::new(),
            cooldown_ms: "0".into(),
            max_fires: "0".into(),
            pre_frames: String::new(),
            post_frames: String::new(),
        };
        d.index = Some(index);
        d
    }
}

type TriggerDraftParts = (
    TriggerCond,
    TriggerAction,
    u32,
    u64,
    u32,
    Option<usize>,
    Option<u32>,
);

fn draft_to_trigger(draft: &TriggerDraft) -> Result<TriggerDraftParts, String> {
    let ch_num = |text: &str| -> u8 { parse_dec(text).clamp(0.0, 255.0) as u8 };
    let cond = match draft.kind {
        "signal" => {
            let signal = draft.signal.trim().to_string();
            if signal.is_empty() {
                return Err("信号名称不能为空".into());
            }
            TriggerCond::SignalCross {
                ch: ch_num(&draft.ch),
                id: parse_hex(&draft.id),
                ext: draft.ext,
                signal,
                threshold: parse_dec(&draft.threshold),
                rising: draft.rising,
            }
        }
        "id" => TriggerCond::IdPresent {
            ch: ch_num(&draft.ch),
            id: parse_hex(&draft.id),
        },
        "error" => TriggerCond::ErrorFrame {
            ch: ch_num(&draft.ch),
        },
        "timeout" => TriggerCond::CycleTimeout {
            ch: ch_num(&draft.ch),
            id: parse_hex(&draft.id),
        },
        "fr_frame" => TriggerCond::FrFramePresent {
            bus: ch_num(&draft.bus),
            slot: parse_dec(&draft.slot).clamp(0.0, 65535.0) as u16,
        },
        "fr_signal" => TriggerCond::FrSignalCross {
            bus: ch_num(&draft.bus),
            slot: parse_dec(&draft.slot).clamp(0.0, 65535.0) as u16,
            signal: draft.signal.trim().to_string(),
            threshold: parse_dec(&draft.threshold),
            rising: draft.rising,
        },
        "payload" => TriggerCond::PayloadMatch {
            ch: ch_num(&draft.ch),
            id: parse_hex(&draft.id),
            ext: draft.ext,
            offset: parse_dec(&draft.offset).clamp(0.0, 255.0) as u8,
            mask: (parse_hex(&draft.mask) & 0xff) as u8,
            value: (parse_hex(&draft.value) & 0xff) as u8,
        },
        "eth_flow" => TriggerCond::EthFlow {
            bus: ch_num(&draft.bus),
            ethertype: (parse_hex(&draft.id) & 0xffff) as u16,
            vlan: if draft.vlan.trim().is_empty() {
                None
            } else {
                Some(parse_dec(&draft.vlan).clamp(0.0, 65535.0) as u16)
            },
        },
        "fr_timeout" => TriggerCond::FrTimeout {
            bus: ch_num(&draft.bus),
            slot: parse_dec(&draft.slot).clamp(0.0, 65535.0) as u16,
        },
        "e2e" => TriggerCond::E2eIssue {
            ch: ch_num(&draft.ch),
            id: parse_hex(&draft.id),
            ext: draft.ext,
        },
        "sysvar" => {
            if draft.key.trim().is_empty() {
                return Err("请选择该规则监视的系统变量".into());
            }
            TriggerCond::SysVar {
                key: draft.key.trim().to_string(),
                threshold: parse_dec(&draft.threshold),
                rising: draft.rising,
            }
        }
        "derived" => {
            if draft.derived_id.trim().is_empty() {
                return Err("请先选择派生通道".into());
            }
            TriggerCond::DerivedSignal {
                id: draft.derived_id.trim().to_string(),
                threshold: parse_dec(&draft.threshold),
                rising: draft.rising,
            }
        }
        "someip" => TriggerCond::SomeIp {
            bus: ch_num(&draft.bus),
            service: (parse_hex(&draft.id) & 0xffff) as u16,
            method: if draft.cond_method.trim().is_empty() {
                None
            } else {
                Some((parse_hex(&draft.cond_method) & 0xffff) as u16)
            },
            message_type: if draft.cond_type.trim().is_empty() {
                None
            } else {
                Some((parse_hex(&draft.cond_type) & 0xff) as u8)
            },
        },
        _ => return Err("未知触发条件".into()),
    };
    let action = match draft.action {
        "start_recording" => TriggerAction::StartRecording,
        "stop_recording" => TriggerAction::StopRecording,
        "send" => TriggerAction::Send {
            ch: ch_num(&draft.send_ch),
            id: parse_hex(&draft.send_id),
        },
        "send_fr" => TriggerAction::SendFr {
            bus: ch_num(&draft.send_ch),
            slot: parse_dec(&draft.send_id).clamp(0.0, 65535.0) as u16,
        },
        "send_eth" => {
            if draft.send_frame.trim().is_empty() {
                return Err("请选择此动作发送的 Ethernet 帧".into());
            }
            let data = crate::generator::parse_hex_bytes(&draft.send_data)
                .ok_or_else(|| "Ethernet 负载必须是完整的十六进制字节".to_string())?;
            TriggerAction::SendEth {
                bus: ch_num(&draft.send_ch),
                frame: draft.send_frame.trim().to_string(),
                data,
            }
        }
        "send_someip" => {
            let values = parse_someip_values(&draft.someip_values);
            let data = if values.is_empty() {
                crate::generator::parse_hex_bytes(&draft.send_data)
                    .ok_or_else(|| "SOME/IP 负载必须是十六进制字节".to_string())?
            } else {
                Vec::new()
            };
            TriggerAction::SendSomeIp {
                bus: ch_num(&draft.send_ch),
                service: parse_dec(&draft.send_id).clamp(0.0, 65535.0) as u16,
                method: (parse_hex(&draft.someip_method) & 0xffff) as u16,
                client: (parse_hex(&draft.someip_client) & 0xffff) as u16,
                session: (parse_hex(&draft.someip_session) & 0xffff) as u16,
                message_type: (parse_hex(&draft.someip_type) & 0xff) as u8,
                data,
                values,
                transport: draft.transport.to_string(),
                host: draft.someip_host.trim().to_string(),
                port: parse_dec(&draft.someip_port).clamp(1.0, 65535.0).round() as u16,
            }
        }
        "clear_trace" => TriggerAction::ClearTrace,
        "insert_marker" => TriggerAction::InsertMarker,
        "set_sysvar" => {
            let value = draft
                .sys_var_value
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| "变量值必须是数字".to_string())?;
            TriggerAction::SetSysVar {
                key: draft.sys_var_key.trim().to_string(),
                value,
            }
        }
        "script" => {
            let value = if draft.script_value.trim().is_empty() {
                None
            } else {
                Some(
                    draft
                        .script_value
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| "脚本参数必须是数字或留空".to_string())?,
                )
            };
            TriggerAction::RunScript {
                name: draft.script_name.trim().to_string(),
                value,
            }
        }
        _ => return Err("未知触发动作".into()),
    };
    let recorder: u32 = draft.recorder.trim().parse().unwrap_or(0);
    let cooldown_us = u64::from(parse_count(&draft.cooldown_ms)) * 1000;
    let max_fires = parse_count(&draft.max_fires);
    let pre_frames = if draft.pre_frames.trim().is_empty() {
        None
    } else {
        Some(parse_count(&draft.pre_frames) as usize)
    };
    let post_frames = if draft.post_frames.trim().is_empty() {
        None
    } else {
        Some(parse_count(&draft.post_frames))
    };
    Ok((
        cond,
        action,
        recorder,
        cooldown_us,
        max_fires,
        pre_frames,
        post_frames,
    ))
}

fn parse_someip_values(text: &str) -> std::collections::BTreeMap<String, f64> {
    let mut out = std::collections::BTreeMap::new();
    for part in text.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((name, raw)) = part.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        if let Ok(value) = raw.trim().parse::<f64>()
            && value.is_finite()
        {
            out.insert(name.to_string(), value);
        }
    }
    out
}

fn input_value(state: &TriggersModal, key: &TriggerInput) -> Option<String> {
    match key {
        TriggerInput::LimitPre => Some(state.limits_pre.clone()),
        TriggerInput::LimitPost => Some(state.limits_post.clone()),
        TriggerInput::LimitCap => Some(state.limits_cap.clone()),
        _ => {
            let draft = state.draft.as_ref()?;
            Some(match key {
                TriggerInput::Ch => draft.ch.clone(),
                TriggerInput::Bus => draft.bus.clone(),
                TriggerInput::Id => draft.id.clone(),
                TriggerInput::Signal => draft.signal.clone(),
                TriggerInput::Threshold => draft.threshold.clone(),
                TriggerInput::Slot => draft.slot.clone(),
                TriggerInput::Key => draft.key.clone(),
                TriggerInput::DerivedId => draft.derived_id.clone(),
                TriggerInput::Offset => draft.offset.clone(),
                TriggerInput::Mask => draft.mask.clone(),
                TriggerInput::Value => draft.value.clone(),
                TriggerInput::Vlan => draft.vlan.clone(),
                TriggerInput::CondMethod => draft.cond_method.clone(),
                TriggerInput::CondType => draft.cond_type.clone(),
                TriggerInput::SendCh => draft.send_ch.clone(),
                TriggerInput::SendId => draft.send_id.clone(),
                TriggerInput::SysVarKey => draft.sys_var_key.clone(),
                TriggerInput::SysVarValue => draft.sys_var_value.clone(),
                TriggerInput::ScriptName => draft.script_name.clone(),
                TriggerInput::ScriptValue => draft.script_value.clone(),
                TriggerInput::SendFrame => draft.send_frame.clone(),
                TriggerInput::SendData => draft.send_data.clone(),
                TriggerInput::SomeIpMethod => draft.someip_method.clone(),
                TriggerInput::SomeIpClient => draft.someip_client.clone(),
                TriggerInput::SomeIpSession => draft.someip_session.clone(),
                TriggerInput::SomeIpType => draft.someip_type.clone(),
                TriggerInput::SomeIpHost => draft.someip_host.clone(),
                TriggerInput::SomeIpPort => draft.someip_port.clone(),
                TriggerInput::SomeIpValues => draft.someip_values.clone(),
                TriggerInput::CooldownMs => draft.cooldown_ms.clone(),
                TriggerInput::MaxFires => draft.max_fires.clone(),
                TriggerInput::PreFrames => draft.pre_frames.clone(),
                TriggerInput::PostFrames => draft.post_frames.clone(),
                TriggerInput::LimitPre | TriggerInput::LimitPost | TriggerInput::LimitCap => {
                    unreachable!()
                }
            })
        }
    }
}

fn set_input_value(state: &mut TriggersModal, key: TriggerInput, text: String) {
    match key {
        TriggerInput::LimitPre => state.limits_pre = text,
        TriggerInput::LimitPost => state.limits_post = text,
        TriggerInput::LimitCap => state.limits_cap = text,
        _ => {
            let Some(draft) = state.draft.as_mut() else {
                return;
            };
            match key {
                TriggerInput::Ch => draft.ch = text,
                TriggerInput::Bus => draft.bus = text,
                TriggerInput::Id => draft.id = text,
                TriggerInput::Signal => draft.signal = text,
                TriggerInput::Threshold => draft.threshold = text,
                TriggerInput::Slot => draft.slot = text,
                TriggerInput::Key => draft.key = text,
                TriggerInput::DerivedId => draft.derived_id = text,
                TriggerInput::Offset => draft.offset = text,
                TriggerInput::Mask => draft.mask = text,
                TriggerInput::Value => draft.value = text,
                TriggerInput::Vlan => draft.vlan = text,
                TriggerInput::CondMethod => draft.cond_method = text,
                TriggerInput::CondType => draft.cond_type = text,
                TriggerInput::SendCh => draft.send_ch = text,
                TriggerInput::SendId => draft.send_id = text,
                TriggerInput::SysVarKey => draft.sys_var_key = text,
                TriggerInput::SysVarValue => draft.sys_var_value = text,
                TriggerInput::ScriptName => draft.script_name = text,
                TriggerInput::ScriptValue => draft.script_value = text,
                TriggerInput::SendFrame => draft.send_frame = text,
                TriggerInput::SendData => draft.send_data = text,
                TriggerInput::SomeIpMethod => draft.someip_method = text,
                TriggerInput::SomeIpClient => draft.someip_client = text,
                TriggerInput::SomeIpSession => draft.someip_session = text,
                TriggerInput::SomeIpType => draft.someip_type = text,
                TriggerInput::SomeIpHost => draft.someip_host = text,
                TriggerInput::SomeIpPort => draft.someip_port = text,
                TriggerInput::SomeIpValues => draft.someip_values = text,
                TriggerInput::CooldownMs => draft.cooldown_ms = text,
                TriggerInput::MaxFires => draft.max_fires = text,
                TriggerInput::PreFrames => draft.pre_frames = text,
                TriggerInput::PostFrames => draft.post_frames = text,
                TriggerInput::LimitPre | TriggerInput::LimitPost | TriggerInput::LimitCap => {}
            }
        }
    }
}

fn build_trigger_file(app: &Session) -> serde_json::Value {
    let bus_name = |index: u8| -> String {
        if let Some(channel) = app.snap.channels.get(index as usize) {
            return channel.name.clone();
        }
        if app.fr_buses.contains_key(&index) {
            return app.fr_bus_name(index);
        }
        if app.eth_buses.contains_key(&index) {
            return app.eth_bus_label(index);
        }
        String::new()
    };
    let rules: Vec<serde_json::Value> = app
        .snap
        .triggers
        .iter()
        .map(|trigger| {
            let (kind, ch, bus, id, ext, signal, threshold, rising, slot, key, derived_id, offset, mask, value, vlan, cond_method, cond_type) =
                match &trigger.cond {
                    TriggerCond::SignalCross {
                        ch, id, ext, signal, threshold, rising,
                    } => ("signal", *ch, 0, *id, *ext, signal.clone(), *threshold, *rising, 0, String::new(), String::new(), 0, 0xff, 0, None, None, None),
                    TriggerCond::IdPresent { ch, id } => ("id", *ch, 0, *id, false, String::new(), 0.0, true, 0, String::new(), String::new(), 0, 0xff, 0, None, None, None),
                    TriggerCond::ErrorFrame { ch } => ("error", *ch, 0, 0, false, String::new(), 0.0, true, 0, String::new(), String::new(), 0, 0xff, 0, None, None, None),
                    TriggerCond::CycleTimeout { ch, id } => ("timeout", *ch, 0, *id, false, String::new(), 0.0, true, 0, String::new(), String::new(), 0, 0xff, 0, None, None, None),
                    TriggerCond::FrFramePresent { bus, slot } => ("fr_frame", 0, *bus, 0, false, String::new(), 0.0, true, *slot, String::new(), String::new(), 0, 0xff, 0, None, None, None),
                    TriggerCond::FrSignalCross { bus, slot, signal, threshold, rising } => ("fr_signal", 0, *bus, 0, false, signal.clone(), *threshold, *rising, *slot, String::new(), String::new(), 0, 0xff, 0, None, None, None),
                    TriggerCond::PayloadMatch { ch, id, ext, offset, mask, value } => ("payload", *ch, 0, *id, *ext, String::new(), 0.0, true, 0, String::new(), String::new(), *offset, *mask, *value, None, None, None),
                    TriggerCond::EthFlow { bus, ethertype, vlan } => ("eth_flow", 0, *bus, u32::from(*ethertype), false, String::new(), 0.0, true, 0, String::new(), String::new(), 0, 0xff, 0, *vlan, None, None),
                    TriggerCond::FrTimeout { bus, slot } => ("fr_timeout", 0, *bus, 0, false, String::new(), 0.0, true, *slot, String::new(), String::new(), 0, 0xff, 0, None, None, None),
                    TriggerCond::E2eIssue { ch, id, ext } => ("e2e", *ch, 0, *id, *ext, String::new(), 0.0, true, 0, String::new(), String::new(), 0, 0xff, 0, None, None, None),
                    TriggerCond::SysVar { key, threshold, rising } => ("sysvar", 0, 0, 0, false, String::new(), *threshold, *rising, 0, key.clone(), String::new(), 0, 0xff, 0, None, None, None),
                    TriggerCond::DerivedSignal { id, threshold, rising } => ("derived", 0, 0, 0, false, String::new(), *threshold, *rising, 0, String::new(), id.clone(), 0, 0xff, 0, None, None, None),
                    TriggerCond::SomeIp { bus, service, method, message_type } => ("someip", 0, *bus, u32::from(*service), false, String::new(), 0.0, true, 0, String::new(), String::new(), 0, 0xff, 0, None, *method, *message_type),
                };
            let cond_bus_name = match kind {
                "sysvar" | "derived" => String::new(),
                "fr_frame" | "fr_signal" | "fr_timeout" | "eth_flow" | "someip" => bus_name(bus),
                _ => bus_name(ch),
            };
            let action_kind = trigger.action.kind();
            let mut send_bus = 0u8;
            let mut send_id = 0u32;
            let mut sys_var_key = String::new();
            let mut sys_var_value: Option<f64> = None;
            let mut script_name = String::new();
            let mut script_value: Option<f64> = None;
            let mut send_frame = String::new();
            let mut send_data = String::new();
            let mut someip_method = 0u16;
            let mut someip_client = 0u16;
            let mut someip_session = 0u16;
            let mut someip_type = 0u8;
            let mut someip_values = std::collections::BTreeMap::new();
            let mut someip_transport = String::new();
            let mut someip_host = String::new();
            let mut someip_port = 0u16;
            match &trigger.action {
                TriggerAction::Send { ch, id } => {
                    send_bus = *ch;
                    send_id = *id;
                }
                TriggerAction::SendFr { bus, slot } => {
                    send_bus = *bus;
                    send_id = u32::from(*slot);
                }
                TriggerAction::SendEth { bus, frame, data } => {
                    send_bus = *bus;
                    send_frame = frame.clone();
                    send_data = crate::generator::hex_of(data);
                }
                TriggerAction::SendSomeIp {
                    bus, service, method, client, session, message_type, data, values, transport, host, port,
                } => {
                    send_bus = *bus;
                    send_id = u32::from(*service);
                    someip_method = *method;
                    someip_client = *client;
                    someip_session = *session;
                    someip_type = *message_type;
                    someip_values = values.clone();
                    someip_transport = transport.clone();
                    someip_host = host.clone();
                    someip_port = *port;
                    send_data = crate::generator::hex_of(data);
                }
                TriggerAction::SetSysVar { key, value } => {
                    sys_var_key = key.clone();
                    sys_var_value = Some(*value);
                }
                TriggerAction::RunScript { name, value } => {
                    script_name = name.clone();
                    script_value = *value;
                }
                TriggerAction::StartRecording
                | TriggerAction::StopRecording
                | TriggerAction::ClearTrace
                | TriggerAction::InsertMarker => {}
            }
            let send_bus_name = if matches!(action_kind, "send" | "send_fr" | "send_eth" | "send_someip") {
                bus_name(send_bus)
            } else {
                String::new()
            };
            serde_json::json!({
                "kind": kind,
                "action": action_kind,
                "recorder": trigger.recorder,
                "enabled": trigger.enabled,
                "busName": cond_bus_name,
                "sendBusName": send_bus_name,
                "channel": if matches!(kind, "sysvar" | "derived") { 0 } else if matches!(kind, "fr_frame" | "fr_signal" | "fr_timeout" | "eth_flow" | "someip") { bus } else { ch },
                "id": id,
                "ext": ext,
                "signal": signal,
                "threshold": threshold,
                "rising": rising,
                "slot": slot,
                "key": key,
                "derivedId": derived_id,
                "sendChannel": send_bus,
                "sendId": send_id,
                "sysVarKey": sys_var_key,
                "sysVarValue": sys_var_value,
                "scriptName": script_name,
                "scriptValue": script_value,
                "sendFrame": send_frame,
                "sendData": send_data,
                "someipMethod": someip_method,
                "someipClient": someip_client,
                "someipSession": someip_session,
                "someipType": someip_type,
                "someipValues": serde_json::to_value(someip_values).unwrap_or_default(),
                "someipTransport": someip_transport,
                "someipHost": someip_host,
                "someipPort": someip_port,
                "condSomeipMethod": cond_method,
                "condSomeipType": cond_type,
                "offset": offset,
                "mask": mask,
                "value": value,
                "vlan": vlan,
                "cooldownMs": trigger.cooldown_us / 1000,
                "maxFires": trigger.max_fires,
                "preFrames": trigger.pre_frames.map(|n| n as u32),
                "postFrames": trigger.post_frames,
            })
        })
        .collect();
    serde_json::json!({
        "format": "roxy-can-triggers",
        "version": 1,
        "triggers": rules,
    })
}

fn resolve_bus_by_name(app: &Session, name: &str, fallback: u8) -> u8 {
    let name = name.trim();
    if name.is_empty() {
        return fallback;
    }
    if let Some((index, _)) = app
        .snap
        .channels
        .iter()
        .enumerate()
        .find(|(index, channel)| channel.name == name || format!("CAN{}", index + 1) == name)
    {
        return index as u8;
    }
    if let Some((bus, _)) = app
        .fr_buses
        .iter()
        .find(|(bus, _)| app.fr_bus_name(**bus) == name || format!("FR{bus}") == name)
    {
        return *bus;
    }
    if let Some((bus, _)) = app
        .eth_buses
        .iter()
        .find(|(bus, _)| app.eth_bus_label(**bus) == name || format!("ETH{bus}") == name)
    {
        return *bus;
    }
    fallback
}

fn parse_trigger_file(app: &Session, raw: &str) -> Result<Vec<TriggerDraft>, String> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|error| format!("文件不是有效的 JSON：{error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "文件不是 JSON 对象".to_string())?;
    if object.get("format").and_then(|v| v.as_str()) != Some("roxy-can-triggers") {
        return Err("这不是 roxy-can 触发器文件".into());
    }
    if object.get("version").and_then(|v| v.as_u64()) != Some(1) {
        return Err(format!(
            "不支持的触发器文件版本 {}",
            object.get("version").and_then(|v| v.as_u64()).unwrap_or(0)
        ));
    }
    let rules = object
        .get("triggers")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "文件不包含触发器规则".to_string())?;
    if rules.is_empty() {
        return Err("文件不包含触发器规则".into());
    }
    if rules.len() > 500 {
        return Err("单个文件中的规则过多（最多 500 条）".into());
    }
    let mut out = Vec::new();
    let action_codes: Vec<&str> = ACTIONS.iter().map(|(code, _)| *code).collect();
    for (index, rule) in rules.iter().enumerate() {
        let rule = rule
            .as_object()
            .ok_or_else(|| format!("规则 {} 不是对象", index + 1))?;
        let kind_code = rule.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        let action_code = rule.get("action").and_then(|v| v.as_str()).unwrap_or("");
        let Some(kind) = KINDS
            .iter()
            .find(|(code, _)| *code == kind_code)
            .map(|(code, _)| *code)
        else {
            return Err(format!("规则 {} 包含未知条件", index + 1));
        };
        if !action_codes.contains(&action_code) {
            return Err(format!("规则 {} 包含未知动作", index + 1));
        }
        let action_code: &'static str = ACTIONS
            .iter()
            .find(|(code, _)| *code == action_code)
            .map(|(code, _)| *code)
            .unwrap();
        let num = |key: &str, fallback: f64| -> f64 {
            rule.get(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .unwrap_or(fallback)
        };
        let text = |key: &str| -> String {
            rule.get(key)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        };
        let mut draft = TriggerDraft::new(kind, app);
        draft.kind = kind;
        draft.action = action_code;
        let fallback_bus = num("channel", 0.0).max(0.0) as u8;
        let bus_name = text("busName");
        let send_bus_name = text("sendBusName");
        let cond_bus = resolve_bus_by_name(app, &bus_name, fallback_bus);
        let send_bus = resolve_bus_by_name(app, &send_bus_name, num("sendChannel", 0.0) as u8);
        match kind {
            "fr_frame" | "fr_signal" | "fr_timeout" | "eth_flow" | "someip" => {
                draft.bus = cond_bus.to_string();
            }
            "sysvar" | "derived" => {}
            _ => draft.ch = cond_bus.to_string(),
        }
        draft.id = format!("{:X}", num("id", 0.0).max(0.0) as u32);
        draft.ext = rule.get("ext").and_then(|v| v.as_bool()).unwrap_or(false);
        draft.signal = text("signal");
        draft.threshold = super::app::fmt_num(num("threshold", 0.0));
        draft.rising = rule.get("rising").and_then(|v| v.as_bool()).unwrap_or(true);
        draft.slot = (num("slot", 0.0).max(0.0) as u32).to_string();
        draft.key = text("key");
        draft.derived_id = text("derivedId");
        draft.offset = (num("offset", 0.0).max(0.0) as u32).to_string();
        draft.mask = format!("{:02X}", num("mask", 255.0) as u32 & 0xff);
        draft.value = format!("{:02X}", num("value", 0.0) as u32 & 0xff);
        draft.vlan = rule
            .get("vlan")
            .and_then(|v| v.as_u64())
            .map(|v| v.to_string())
            .unwrap_or_default();
        draft.cond_method = rule
            .get("condSomeipMethod")
            .and_then(|v| v.as_u64())
            .map(|v| format!("{v:X}"))
            .unwrap_or_default();
        draft.cond_type = rule
            .get("condSomeipType")
            .and_then(|v| v.as_u64())
            .map(|v| format!("{v:X}"))
            .unwrap_or_default();
        draft.recorder = (num("recorder", 0.0) as u32).to_string();
        draft.cooldown_ms = (num("cooldownMs", 0.0) as u32).to_string();
        draft.max_fires = (num("maxFires", 0.0) as u32).to_string();
        draft.pre_frames = rule
            .get("preFrames")
            .and_then(|v| v.as_u64())
            .map(|v| v.to_string())
            .unwrap_or_default();
        draft.post_frames = rule
            .get("postFrames")
            .and_then(|v| v.as_u64())
            .map(|v| v.to_string())
            .unwrap_or_default();
        draft.send_ch = send_bus.to_string();
        draft.send_id = match action_code {
            "send" => format!("{:X}", num("sendId", 0.0).max(0.0) as u32),
            "send_someip" => (num("sendId", 0.0) as u64).to_string(),
            _ => (num("sendId", 0.0) as u64).to_string(),
        };
        draft.sys_var_key = text("sysVarKey");
        draft.sys_var_value = rule
            .get("sysVarValue")
            .and_then(|v| v.as_f64())
            .map(super::app::fmt_num)
            .unwrap_or_else(|| "0".into());
        draft.script_name = text("scriptName");
        draft.script_value = rule
            .get("scriptValue")
            .and_then(|v| v.as_f64())
            .map(super::app::fmt_num)
            .unwrap_or_default();
        draft.send_frame = text("sendFrame");
        draft.send_data = text("sendData");
        draft.someip_method = format!("{:X}", num("someipMethod", 0.0) as u32);
        draft.someip_client = format!("{:X}", num("someipClient", 0.0) as u32);
        draft.someip_session = format!("{:X}", num("someipSession", 0.0) as u32);
        draft.someip_type = format!("{:X}", num("someipType", 2.0) as u32);
        draft.someip_host = if text("someipHost").is_empty() {
            "127.0.0.1".into()
        } else {
            text("someipHost")
        };
        draft.someip_port = if rule.get("someipPort").is_some() {
            (num("someipPort", 30490.0) as u32).to_string()
        } else {
            "30490".into()
        };
        draft.transport = if text("someipTransport").eq_ignore_ascii_case("tcp") {
            "tcp"
        } else {
            "udp"
        };
        if let Some(values) = rule.get("someipValues").and_then(|v| v.as_object()) {
            draft.someip_values = values
                .iter()
                .filter_map(|(name, value)| {
                    value
                        .as_f64()
                        .filter(|v| v.is_finite())
                        .map(|v| format!("{name}={}", super::app::fmt_num(v)))
                })
                .collect::<Vec<_>>()
                .join("; ");
        }
        // Validate via the same save path before accepting any rule.
        draft_to_trigger(&draft).map_err(|error| format!("规则 {}：{error}", index + 1))?;
        out.push(draft);
    }
    Ok(out)
}

impl NativeApp {
    pub(super) fn handle_triggers_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        let editing =
            matches!(&self.ui.modal, Some(Modal::Triggers(state)) if state.input.is_some());
        if editing {
            match ev.key {
                Key::Esc => {
                    self.execute_triggers_action(TriggersAction::CancelInput);
                    return;
                }
                Key::Enter => {
                    let _ = self.commit_triggers_input();
                    return;
                }
                _ => {}
            }
            if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                && let Some((_, input)) = state.input.as_mut()
            {
                input.handle_key(ev, ticks);
            }
            return;
        }
        match ev.key {
            Key::Esc => {
                let has_draft =
                    matches!(&self.ui.modal, Some(Modal::Triggers(state)) if state.draft.is_some());
                if has_draft {
                    self.execute_triggers_action(TriggersAction::CancelDraft);
                } else {
                    self.execute_triggers_action(TriggersAction::Close);
                }
            }
            Key::Up => self.triggers_scroll(-1),
            Key::Down => self.triggers_scroll(1),
            Key::PageUp => self.triggers_scroll(-8),
            Key::PageDown => self.triggers_scroll(8),
            _ => {}
        }
    }

    fn triggers_scroll(&mut self, delta: i64) {
        if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
            if state.draft.is_some() {
                state.form_scroll.scroll_by(delta as i32);
            } else {
                state.list_scroll.scroll_by(delta as i32);
            }
        }
    }

    fn triggers_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
            state.error = message.clone();
        }
        self.session.fail(message);
    }

    fn start_triggers_input(&mut self, key: TriggerInput) {
        let same = matches!(
            &self.ui.modal,
            Some(Modal::Triggers(state)) if state.input.as_ref().is_some_and(|(active, _)| *active == key)
        );
        if same {
            return;
        }
        if !self.commit_triggers_input() {
            return;
        }
        let value = match &self.ui.modal {
            Some(Modal::Triggers(state)) => input_value(state, &key),
            _ => None,
        };
        let Some(value) = value else {
            return;
        };
        if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
            state.input = Some((key, TextInputState::with_text(value)));
            state.error.clear();
        }
    }

    pub(super) fn commit_triggers_input(&mut self) -> bool {
        let Some((key, text)) = (match &self.ui.modal {
            Some(Modal::Triggers(state)) => state
                .input
                .as_ref()
                .map(|(key, input)| (key.clone(), input.text().to_string())),
            _ => None,
        }) else {
            return true;
        };
        if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
            set_input_value(state, key, text);
            state.input = None;
            state.error.clear();
        }
        true
    }

    pub(super) fn execute_triggers_action(&mut self, action: TriggersAction) {
        if matches!(action, TriggersAction::Close) {
            self.ui.modal = None;
            return;
        }
        if matches!(action, TriggersAction::CancelInput) {
            if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                state.input = None;
                state.error.clear();
            }
            return;
        }
        if let TriggersAction::StartInput(key) = &action {
            self.start_triggers_input(key.clone());
            self.position_started_text_input();
            return;
        }
        if !self.commit_triggers_input() {
            return;
        }
        match action {
            TriggersAction::AddKindMenu => {
                let current = match &self.ui.modal {
                    Some(Modal::Triggers(state)) => state.add_kind,
                    _ => return,
                };
                self.open_dropdown(
                    KINDS
                        .iter()
                        .enumerate()
                        .map(|(index, (_, label))| {
                            (
                                (*label).to_string(),
                                index == current,
                                MenuAction::TriggersCmd(TriggersAction::SetAddKind(index)),
                            )
                        })
                        .collect(),
                );
            }
            TriggersAction::SetAddKind(index) => {
                if index < KINDS.len()
                    && let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                {
                    state.add_kind = index;
                    state.error.clear();
                }
            }
            TriggersAction::AddRule => {
                let kind = match &self.ui.modal {
                    Some(Modal::Triggers(state)) => KINDS[state.add_kind].0,
                    _ => return,
                };
                let draft = TriggerDraft::new(kind, &self.session);
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                    state.draft = Some(draft);
                    state.input = None;
                    state.form_scroll = ScrollState::new();
                    state.error.clear();
                }
            }
            TriggersAction::Edit(index) => {
                let Some(trigger) = self.session.snap.triggers.get(index).cloned() else {
                    return;
                };
                let draft = draft_of(index, &trigger);
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                    state.draft = Some(draft);
                    state.input = None;
                    state.form_scroll = ScrollState::new();
                    state.error.clear();
                }
            }
            TriggersAction::Copy(index) => {
                self.session
                    .apply_trigger_cmds(vec![TriggerCmd::Duplicate(index)]);
            }
            TriggersAction::Remove(index) => {
                self.session
                    .apply_trigger_cmds(vec![TriggerCmd::Remove(index)]);
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                    if state
                        .draft
                        .as_ref()
                        .is_some_and(|draft| draft.index == Some(index))
                    {
                        state.draft = None;
                    } else if let Some(draft) = state.draft.as_mut()
                        && let Some(current) = draft.index
                        && current > index
                    {
                        draft.index = Some(current - 1);
                    }
                    state.error.clear();
                }
            }
            TriggersAction::ToggleEnabled(index, on) => {
                self.session
                    .apply_trigger_cmds(vec![TriggerCmd::SetEnabled { index, on }]);
            }
            TriggersAction::Rearm(index) => {
                self.session
                    .apply_trigger_cmds(vec![TriggerCmd::RearmOne(index)]);
            }
            TriggersAction::RearmAll => {
                self.session.apply_trigger_cmds(vec![TriggerCmd::Rearm]);
            }
            TriggersAction::Save => {
                let draft = match &self.ui.modal {
                    Some(Modal::Triggers(state)) => state.draft.clone(),
                    _ => None,
                };
                let Some(draft) = draft else {
                    return;
                };
                let (cond, action, recorder, cooldown_us, max_fires, pre_frames, post_frames) =
                    match draft_to_trigger(&draft) {
                        Ok(values) => values,
                        Err(error) => {
                            if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                                state.error = error;
                            }
                            return;
                        }
                    };
                self.session.settle();
                if let Some(index) = draft.index {
                    if index < self.session.snap.triggers.len() {
                        self.session.apply_trigger_cmds(vec![TriggerCmd::Edit {
                            index,
                            cond,
                            action,
                            recorder,
                            cooldown_us,
                            max_fires,
                            pre_frames,
                            post_frames,
                        }]);
                    }
                } else {
                    let index = self.session.snap.triggers.len();
                    self.session.apply_trigger_cmds(vec![
                        TriggerCmd::AddCond(cond.clone()),
                        TriggerCmd::Edit {
                            index,
                            cond,
                            action,
                            recorder,
                            cooldown_us,
                            max_fires,
                            pre_frames,
                            post_frames,
                        },
                    ]);
                }
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                    state.draft = None;
                    state.input = None;
                    state.error.clear();
                }
            }
            TriggersAction::CancelDraft => {
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                    state.draft = None;
                    state.input = None;
                    state.error.clear();
                }
            }
            TriggersAction::KindMenu => {
                let current = match &self.ui.modal {
                    Some(Modal::Triggers(state)) => state.draft.as_ref().map(|draft| {
                        KINDS
                            .iter()
                            .position(|(code, _)| *code == draft.kind)
                            .unwrap_or(0)
                    }),
                    _ => None,
                };
                let Some(current) = current else {
                    return;
                };
                self.open_dropdown(
                    KINDS
                        .iter()
                        .enumerate()
                        .map(|(index, (_, label))| {
                            (
                                (*label).to_string(),
                                index == current,
                                MenuAction::TriggersCmd(TriggersAction::SetKind(index)),
                            )
                        })
                        .collect(),
                );
            }
            TriggersAction::SetKind(index) => {
                if let Some((code, _)) = KINDS.get(index)
                    && let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.draft.as_mut()
                {
                    draft.kind = code;
                    state.form_scroll = ScrollState::new();
                }
            }
            TriggersAction::ActionMenu => {
                let current = match &self.ui.modal {
                    Some(Modal::Triggers(state)) => state.draft.as_ref().map(|draft| {
                        ACTIONS
                            .iter()
                            .position(|(code, _)| *code == draft.action)
                            .unwrap_or(0)
                    }),
                    _ => None,
                };
                let Some(current) = current else {
                    return;
                };
                self.open_dropdown(
                    ACTIONS
                        .iter()
                        .enumerate()
                        .map(|(index, (_, label))| {
                            (
                                (*label).to_string(),
                                index == current,
                                MenuAction::TriggersCmd(TriggersAction::SetAction(index)),
                            )
                        })
                        .collect(),
                );
            }
            TriggersAction::SetAction(index) => {
                if let Some((code, _)) = ACTIONS.get(index)
                    && let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.draft.as_mut()
                {
                    draft.action = code;
                    state.form_scroll = ScrollState::new();
                }
            }
            TriggersAction::RecorderMenu => {
                let current = match &self.ui.modal {
                    Some(Modal::Triggers(state)) => {
                        state.draft.as_ref().map(|draft| draft.recorder.clone())
                    }
                    _ => None,
                };
                let Some(current) = current else {
                    return;
                };
                let mut choices: Vec<(String, String)> =
                    vec![("0".to_string(), "全部录制器".to_string())];
                for recorder in &self.session.snap.recorders {
                    choices.push((recorder.id.to_string(), format!("录制器 {}", recorder.id)));
                }
                self.open_dropdown(
                    choices
                        .into_iter()
                        .map(|(value, label)| {
                            let active = value == current;
                            (
                                label,
                                active,
                                MenuAction::TriggersCmd(TriggersAction::SetRecorder(value)),
                            )
                        })
                        .collect(),
                );
            }
            TriggersAction::SetRecorder(value) => {
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.draft.as_mut()
                {
                    draft.recorder = value;
                }
            }
            TriggersAction::TransportMenu => {
                let current = match &self.ui.modal {
                    Some(Modal::Triggers(state)) => {
                        state.draft.as_ref().map(|draft| draft.transport)
                    }
                    _ => None,
                };
                let Some(current) = current else {
                    return;
                };
                self.open_dropdown(
                    [("udp", "UDP"), ("tcp", "TCP")]
                        .into_iter()
                        .map(|(value, label)| {
                            (
                                label.to_string(),
                                value == current,
                                MenuAction::TriggersCmd(TriggersAction::SetTransport(
                                    value.to_string(),
                                )),
                            )
                        })
                        .collect(),
                );
            }
            TriggersAction::SetTransport(value) => {
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.draft.as_mut()
                {
                    draft.transport = if value == "tcp" { "tcp" } else { "udp" };
                    state.form_scroll = ScrollState::new();
                }
            }
            TriggersAction::ToggleExt => {
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.draft.as_mut()
                {
                    draft.ext = !draft.ext;
                }
            }
            TriggersAction::ToggleRising => {
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.draft.as_mut()
                {
                    draft.rising = !draft.rising;
                }
            }
            TriggersAction::ApplyLimits => {
                let (pre, post, cap) = match &self.ui.modal {
                    Some(Modal::Triggers(state)) => (
                        parse_count(&state.limits_pre) as usize,
                        parse_count(&state.limits_post),
                        parse_count(&state.limits_cap) as usize,
                    ),
                    _ => return,
                };
                self.session.apply_trigger_cmds(vec![
                    TriggerCmd::SetPreFrames(pre),
                    TriggerCmd::SetPostFrames(post),
                    TriggerCmd::SetMarkerCap(cap),
                ]);
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            TriggersAction::Export => {
                self.session.settle();
                let json = serde_json::to_string_pretty(&build_trigger_file(&self.session))
                    .unwrap_or_default();
                let Some(path) = NativeApp::pick_save_path_owner(
                    self.ui.window_handle,
                    "导出触发器规则",
                    "triggers.rxtriggers",
                    "rxtriggers",
                ) else {
                    return;
                };
                match std::fs::write(&path, json) {
                    Ok(()) => {
                        self.session.status = format!("触发器已导出：{}", path.to_string_lossy());
                    }
                    Err(error) => self.triggers_error(format!("触发器导出失败：{error}")),
                }
            }
            TriggersAction::Import => {
                let Some(path) = NativeApp::pick_open_path_owner(
                    self.ui.window_handle,
                    "导入触发器规则",
                    vec![("触发器规则 (*.rxtriggers)", "*.rxtriggers")],
                ) else {
                    return;
                };
                let raw = match std::fs::read_to_string(&path) {
                    Ok(raw) => raw,
                    Err(error) => {
                        self.triggers_error(format!("触发器导入失败：{error}"));
                        return;
                    }
                };
                let drafts = match parse_trigger_file(&self.session, &raw) {
                    Ok(drafts) => drafts,
                    Err(error) => {
                        self.triggers_error(error);
                        return;
                    }
                };
                self.session.settle();
                let start = self.session.snap.triggers.len();
                let mut cmds = Vec::new();
                for (offset, draft) in drafts.iter().enumerate() {
                    let Ok((
                        cond,
                        action,
                        recorder,
                        cooldown_us,
                        max_fires,
                        pre_frames,
                        post_frames,
                    )) = draft_to_trigger(draft)
                    else {
                        continue;
                    };
                    let index = start + offset;
                    cmds.push(TriggerCmd::AddCond(cond.clone()));
                    cmds.push(TriggerCmd::Edit {
                        index,
                        cond,
                        action,
                        recorder,
                        cooldown_us,
                        max_fires,
                        pre_frames,
                        post_frames,
                    });
                }
                if !cmds.is_empty() {
                    self.session.apply_trigger_cmds(cmds);
                    self.session.status = format!("已导入 {} 条触发器规则", drafts.len());
                }
                if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            TriggersAction::Close | TriggersAction::StartInput(_) | TriggersAction::CancelInput => {
            }
        }
    }

    pub(super) fn handle_triggers_mouse(&mut self, m: MouseEvent) {
        let list = self.ui.modal_list;
        let detail = self.ui.modal_detail;
        let list_lane =
            list.map(|list| Rect::new(list.right() - 1, list.y + 1, 1, list.h.saturating_sub(1)));
        let form_lane =
            detail.map(|form| Rect::new(form.right() - 1, form.y + 1, 1, form.h.saturating_sub(1)));
        if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
            if state.list_scroll.is_dragging() {
                if let Some(lane) = list_lane {
                    state.list_scroll.handle_scrollbar_mouse(lane, m);
                }
                return;
            }
            if state.form_scroll.is_dragging() {
                if let Some(lane) = form_lane {
                    state.form_scroll.handle_scrollbar_mouse(lane, m);
                }
                return;
            }
            if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
                if let Some(lane) = list_lane
                    && lane.contains(m.x, m.y)
                    && state.list_scroll.can_scroll()
                {
                    state.list_scroll.handle_scrollbar_mouse(lane, m);
                    return;
                }
                if let Some(lane) = form_lane
                    && lane.contains(m.x, m.y)
                    && state.form_scroll.can_scroll()
                {
                    state.form_scroll.handle_scrollbar_mouse(lane, m);
                    return;
                }
            }
        }
        if matches!(m.kind, MouseKind::Move) {
            if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                if let Some(lane) = list_lane {
                    state.list_scroll.handle_scrollbar_mouse(lane, m);
                } else {
                    state.list_scroll.clear_scrollbar_hover();
                }
                if let Some(lane) = form_lane {
                    state.form_scroll.handle_scrollbar_mouse(lane, m);
                } else {
                    state.form_scroll.clear_scrollbar_hover();
                }
            }
            return;
        }
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
            if let Some(Modal::Triggers(state)) = self.ui.modal.as_mut() {
                if state.draft.is_some() {
                    if let Some(rect) = detail {
                        state.form_scroll.handle_mouse(rect, m);
                    }
                } else if let Some(rect) = list {
                    state.list_scroll.handle_mouse(rect, m);
                }
            }
            return;
        }
        if let MouseKind::Down(button) = m.kind
            && button == MouseButton::Left
        {
            let hit = self.take_modal_hit(m);
            match hit {
                Some(Hit::Triggers(action)) => self.execute_triggers_action(action),
                None => {
                    let _ = self.commit_triggers_input();
                }
                _ => {}
            }
        }
    }
}

enum Control {
    Text(TriggerInput),
    Toggle(bool, TriggersAction),
    Select(String, TriggersAction),
}

fn form_specs(draft: &TriggerDraft) -> Vec<(&'static str, Control)> {
    let mut rows: Vec<(&'static str, Control)> = vec![
        (
            "条件",
            Control::Select(kind_label(draft.kind).to_string(), TriggersAction::KindMenu),
        ),
        (
            "动作",
            Control::Select(
                action_label(draft.action).to_string(),
                TriggersAction::ActionMenu,
            ),
        ),
    ];
    match draft.kind {
        "signal" => rows.extend([
            ("通道", Control::Text(TriggerInput::Ch)),
            ("ID（十六进制）", Control::Text(TriggerInput::Id)),
            (
                "扩展 ID",
                Control::Toggle(draft.ext, TriggersAction::ToggleExt),
            ),
            ("信号", Control::Text(TriggerInput::Signal)),
            ("阈值", Control::Text(TriggerInput::Threshold)),
            (
                "上升沿",
                Control::Toggle(draft.rising, TriggersAction::ToggleRising),
            ),
        ]),
        "id" | "timeout" | "e2e" => {
            rows.push(("通道", Control::Text(TriggerInput::Ch)));
            rows.push(("ID（十六进制）", Control::Text(TriggerInput::Id)));
            if draft.kind == "e2e" {
                rows.push((
                    "扩展 ID",
                    Control::Toggle(draft.ext, TriggersAction::ToggleExt),
                ));
            }
        }
        "error" => rows.push(("通道", Control::Text(TriggerInput::Ch))),
        "fr_frame" | "fr_timeout" => {
            rows.push(("FR 总线", Control::Text(TriggerInput::Bus)));
            rows.push(("时隙", Control::Text(TriggerInput::Slot)));
        }
        "fr_signal" => {
            rows.push(("FR 总线", Control::Text(TriggerInput::Bus)));
            rows.push(("时隙", Control::Text(TriggerInput::Slot)));
            rows.push(("信号", Control::Text(TriggerInput::Signal)));
            rows.push(("阈值", Control::Text(TriggerInput::Threshold)));
            rows.push((
                "上升沿",
                Control::Toggle(draft.rising, TriggersAction::ToggleRising),
            ));
        }
        "sysvar" => {
            rows.push(("变量", Control::Text(TriggerInput::Key)));
            rows.push(("阈值", Control::Text(TriggerInput::Threshold)));
            rows.push((
                "上升沿",
                Control::Toggle(draft.rising, TriggersAction::ToggleRising),
            ));
        }
        "derived" => {
            rows.push(("派生 ID", Control::Text(TriggerInput::DerivedId)));
            rows.push(("阈值", Control::Text(TriggerInput::Threshold)));
            rows.push((
                "上升沿",
                Control::Toggle(draft.rising, TriggersAction::ToggleRising),
            ));
        }
        "payload" => {
            rows.push(("通道", Control::Text(TriggerInput::Ch)));
            rows.push(("ID（十六进制）", Control::Text(TriggerInput::Id)));
            rows.push((
                "扩展 ID",
                Control::Toggle(draft.ext, TriggersAction::ToggleExt),
            ));
            rows.push(("偏移", Control::Text(TriggerInput::Offset)));
            rows.push(("掩码（十六进制）", Control::Text(TriggerInput::Mask)));
            rows.push(("值（十六进制）", Control::Text(TriggerInput::Value)));
        }
        "eth_flow" => {
            rows.push(("ETH 总线", Control::Text(TriggerInput::Bus)));
            rows.push(("EtherType（十六进制）", Control::Text(TriggerInput::Id)));
            rows.push(("VLAN", Control::Text(TriggerInput::Vlan)));
        }
        "someip" => {
            rows.push(("ETH 总线", Control::Text(TriggerInput::Bus)));
            rows.push(("服务（十六进制）", Control::Text(TriggerInput::Id)));
            rows.push(("方法（十六进制）", Control::Text(TriggerInput::CondMethod)));
            rows.push(("类型（十六进制）", Control::Text(TriggerInput::CondType)));
        }
        _ => {}
    }
    match draft.action {
        "start_recording" | "stop_recording" => {
            let recorders: String = draft.recorder.clone();
            rows.push((
                "录制器",
                Control::Select(
                    if recorders == "0" {
                        "全部录制器".to_string()
                    } else {
                        format!("录制器 {recorders}")
                    },
                    TriggersAction::RecorderMenu,
                ),
            ));
        }
        "send" => {
            rows.push(("发送总线", Control::Text(TriggerInput::SendCh)));
            rows.push(("发送 ID（十六进制）", Control::Text(TriggerInput::SendId)));
        }
        "send_fr" => {
            rows.push(("FR 总线", Control::Text(TriggerInput::SendCh)));
            rows.push(("时隙", Control::Text(TriggerInput::SendId)));
        }
        "send_eth" => {
            rows.push(("ETH 总线", Control::Text(TriggerInput::SendCh)));
            rows.push(("帧", Control::Text(TriggerInput::SendFrame)));
            rows.push(("负载十六进制", Control::Text(TriggerInput::SendData)));
        }
        "send_someip" => {
            rows.push(("ETH 总线", Control::Text(TriggerInput::SendCh)));
            rows.push(("服务", Control::Text(TriggerInput::SendId)));
            rows.push((
                "方法（十六进制）",
                Control::Text(TriggerInput::SomeIpMethod),
            ));
            rows.push((
                "客户端（十六进制）",
                Control::Text(TriggerInput::SomeIpClient),
            ));
            rows.push((
                "会话（十六进制）",
                Control::Text(TriggerInput::SomeIpSession),
            ));
            rows.push(("类型（十六进制）", Control::Text(TriggerInput::SomeIpType)));
            rows.push((
                "传输协议",
                Control::Select(
                    draft.transport.to_uppercase(),
                    TriggersAction::TransportMenu,
                ),
            ));
            if draft.transport == "tcp" {
                rows.push(("TCP 主机", Control::Text(TriggerInput::SomeIpHost)));
                rows.push(("TCP 端口", Control::Text(TriggerInput::SomeIpPort)));
            }
            rows.push(("字段", Control::Text(TriggerInput::SomeIpValues)));
            rows.push(("负载十六进制", Control::Text(TriggerInput::SendData)));
        }
        "set_sysvar" => {
            rows.push(("变量键", Control::Text(TriggerInput::SysVarKey)));
            rows.push(("值", Control::Text(TriggerInput::SysVarValue)));
        }
        "script" => {
            rows.push(("动作名称", Control::Text(TriggerInput::ScriptName)));
            rows.push(("参数", Control::Text(TriggerInput::ScriptValue)));
        }
        _ => {}
    }
    rows.extend([
        ("冷却 (ms)", Control::Text(TriggerInput::CooldownMs)),
        ("最大触发次数", Control::Text(TriggerInput::MaxFires)),
        ("前置帧数", Control::Text(TriggerInput::PreFrames)),
        ("后置帧数", Control::Text(TriggerInput::PostFrames)),
    ]);
    rows
}

fn draw_trig_button(
    hits: &mut Vec<(Rect, Hit)>,
    view: &mut View<'_>,
    rect: Rect,
    label: &str,
    style: Style,
    action: TriggersAction,
) {
    if rect.is_empty() {
        return;
    }
    super::theme::render_button(view, rect, label, style, true);
    hits.push((rect, Hit::Triggers(action)));
}

#[allow(clippy::too_many_arguments)]
fn draw_trig_field(
    view: &mut View<'_>,
    rect: Rect,
    state: &mut TriggersModal,
    key: TriggerInput,
    display: &str,
    placeholder: bool,
    p: &Palette,
    ticks: u64,
    hits: &mut Vec<(Rect, Hit)>,
) {
    if rect.is_empty() {
        return;
    }
    let active = state
        .input
        .as_ref()
        .is_some_and(|(active_key, _)| *active_key == key);
    let input = if active {
        state.input.as_mut().map(|(_, input)| input)
    } else {
        None
    };
    form::draw_input_field(
        view,
        rect,
        input,
        active,
        display,
        placeholder,
        None,
        p,
        ticks,
    );
    hits.push((rect, Hit::Triggers(TriggersAction::StartInput(key))));
}

pub(super) fn draw_triggers_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let width = view.width().saturating_sub(4).clamp(72, 128);
    let height = view.height().saturating_sub(2).clamp(18, 40);
    let rect = Rect::new(
        view.width().saturating_sub(width) / 2,
        view.height().saturating_sub(height) / 2,
        width,
        height,
    );
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    let ticks = ui.ticks;
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let danger = Style::new().fg(p.error).bg(p.button);
    let accent = Style::new().fg(p.accent).bg(p.button);
    let bold = Style::new().fg(p.strong).bold();
    let title = format!(" 触发器  ·  {} 条规则 ", app.snap.triggers.len());
    view.print(rect.x + 1, rect.y, &title, title_style(p));
    let close_x = rect.right().saturating_sub(8);

    let (hits, list_rect, form_rect) = {
        let Some(Modal::Triggers(state)) = ui.modal.as_mut() else {
            return;
        };
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        let mut form_rect_out: Option<Rect> = None;
        draw_trig_button(
            &mut hits,
            view,
            Rect::new(close_x, rect.y, 7, 1),
            "Esc",
            btn,
            TriggersAction::Close,
        );
        let toolbar_y = rect.y + 1;
        let mut hx = rect.x + 1;
        let kind_label_text = format!("{} ▾", KINDS[state.add_kind].1);
        let kind_w = (KINDS
            .iter()
            .map(|(_, label)| text_width(&format!("{label} ▾")))
            .max()
            .unwrap_or(0)
            .max(text_width(&kind_label_text))
            + 2) as u16;
        if hx + kind_w + 5 < rect.right().saturating_sub(2) {
            draw_trig_button(
                &mut hits,
                view,
                Rect::new(hx, toolbar_y, kind_w, 1),
                &kind_label_text,
                btn,
                TriggersAction::AddKindMenu,
            );
            hx += kind_w + 1;
            draw_trig_button(
                &mut hits,
                view,
                Rect::new(hx, toolbar_y, 5, 1),
                "添加",
                primary,
                TriggersAction::AddRule,
            );
            hx += 6;
        }
        let mut rx = rect.right().saturating_sub(2);
        for (label, action) in [
            ("导入", TriggersAction::Import),
            ("导出", TriggersAction::Export),
            ("全部重置", TriggersAction::RearmAll),
        ] {
            let w = (text_width(label) + 2) as u16;
            if rx < hx + w {
                break;
            }
            rx = rx.saturating_sub(w);
            draw_trig_button(
                &mut hits,
                view,
                Rect::new(rx, toolbar_y, w, 1),
                label,
                if label == "全部重置" { accent } else { btn },
                action,
            );
            rx = rx.saturating_sub(1);
        }

        let limits_y = rect.bottom().saturating_sub(2);
        let footer_y = rect.bottom().saturating_sub(1);
        let footer_rule_y = limits_y.saturating_sub(1);
        let body_top = rect.y + 2;
        let body_bottom = footer_rule_y;
        let draft_len = state
            .draft
            .as_ref()
            .map(|draft| form_specs(draft).len())
            .unwrap_or(0);
        let list_h = if state.draft.is_some() {
            (app.snap.triggers.len() + 1).clamp(3, 8) as u16 + 1
        } else {
            body_bottom.saturating_sub(body_top)
        };
        let list = Rect::new(
            rect.x + 2,
            body_top,
            rect.w.saturating_sub(4),
            list_h.min(body_bottom.saturating_sub(body_top)),
        );
        let list_rect_out = Some(list);
        view.fill_bg(list, p.table_row);
        state.list_scroll.set_len(app.snap.triggers.len());
        state.list_scroll.set_viewport(list.h.saturating_sub(1));
        let offset = state.list_scroll.offset();
        let visible_rows = list.h.saturating_sub(1) as usize;
        if app.snap.triggers.is_empty() {
            view.print(list.x + 1, list.y, "暂无触发规则。", st(p.dim));
            view.print(
                list.x + 1,
                list.y + 1,
                "在上方选择条件类型，然后点击添加。",
                st(p.dim),
            );
        } else {
            view.fill_bg(
                Rect::new(list.x, list.y, list.w.saturating_sub(1), 1),
                p.panel_alt,
            );
            view.print(
                list.x + 1,
                list.y,
                &TableState::clip_text(
                    "开  #  条件 → 动作                                      触发  上次     操作",
                    list.w.saturating_sub(2),
                ),
                Style::new().fg(p.muted).bold(),
            );
            let rows_y = list.y + 1;
            for (index, trigger) in app
                .snap
                .triggers
                .iter()
                .enumerate()
                .skip(offset)
                .take(visible_rows)
            {
                let ry = rows_y + (index - offset) as u16;
                if ry >= list.bottom() {
                    break;
                }
                let editing = state
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.index == Some(index));
                if editing {
                    view.fill_bg(Rect::new(list.x, ry, list.w, 1), p.selection_row);
                }
                let row_bg = if editing {
                    p.selection_row
                } else {
                    p.table_row
                };
                let check_rect = Rect::new(list.x, ry, CHOICE_GLYPH_WIDTH, 1);
                theme::render_checkbox(
                    view,
                    check_rect,
                    "",
                    trigger.enabled,
                    if trigger.enabled {
                        Style::new().fg(p.accent).bg(row_bg).bold()
                    } else {
                        Style::new().fg(p.dim).bg(row_bg)
                    },
                    true,
                );
                hits.push((
                    check_rect,
                    Hit::Triggers(TriggersAction::ToggleEnabled(index, !trigger.enabled)),
                ));
                let last = if trigger.last_fire_t_us == 0 {
                    "—".to_string()
                } else {
                    format!("{:.3}s", trigger.last_fire_t_us as f64 / 1e6)
                };
                let summary = format!(
                    "{}  {} → {}",
                    index + 1,
                    kind_label(condition_kind(&trigger.cond)),
                    trigger_action_text(&trigger.action),
                );
                let buttons_w = 17u16;
                let summary_w = list.w.saturating_sub(4 + buttons_w + 24);
                view.print(
                    list.x + 4,
                    ry,
                    &TableState::clip_text(&summary, summary_w),
                    if trigger.enabled {
                        st(p.text)
                    } else {
                        st(p.dim)
                    },
                );
                view.print(
                    list.right().saturating_sub(18),
                    ry,
                    &format!(
                        "{:>3}  {:<6}",
                        trigger.fired,
                        TableState::clip_text(&last, 6)
                    ),
                    st(p.muted),
                );
                let mut bx = list.right().saturating_sub(buttons_w + 1);
                for (label, action, style) in [
                    (
                        "重置",
                        TriggersAction::Rearm(index),
                        Style::new().fg(p.accent).bold(),
                    ),
                    (
                        "复制",
                        TriggersAction::Copy(index),
                        Style::new().fg(p.muted),
                    ),
                    (
                        "编辑",
                        TriggersAction::Edit(index),
                        Style::new().fg(p.accent).bold(),
                    ),
                    (
                        "×",
                        TriggersAction::Remove(index),
                        Style::new().fg(p.error).bold(),
                    ),
                ] {
                    let w = text_width(label) as u16;
                    view.print(bx, ry, label, style);
                    hits.push((Rect::new(bx, ry, w, 1), Hit::Triggers(action)));
                    bx += w + 1;
                }
            }
        }
        if state.list_scroll.can_scroll() {
            state.list_scroll.draw_scrollbar(
                view,
                Rect::new(list.right() - 1, list.y + 1, 1, list.h.saturating_sub(1)),
                &p.scrollbar_style(),
            );
        }

        if let Some(draft) = state.draft.clone() {
            let form = Rect::new(
                rect.x + 2,
                list.bottom() + 1,
                rect.w.saturating_sub(4),
                limits_y.saturating_sub(list.bottom() + 2),
            );
            form_rect_out = Some(form);
            view.hline(
                rect.x + 1,
                list.bottom(),
                rect.w.saturating_sub(2),
                Line::thin(p.border_soft),
            );
            view.fill_bg(
                Rect::new(form.x, form.y, form.w.saturating_sub(18), 1),
                p.panel_alt,
            );
            let header = if let Some(index) = draft.index {
                format!(" 编辑规则 {} · {}", index + 1, kind_label(draft.kind))
            } else {
                format!(" 新建规则 · {}", kind_label(draft.kind))
            };
            view.print(form.x, form.y, &header, bold);
            draw_trig_button(
                &mut hits,
                view,
                Rect::new(form.right().saturating_sub(17), form.y, 8, 1),
                "取消",
                btn,
                TriggersAction::CancelDraft,
            );
            draw_trig_button(
                &mut hits,
                view,
                Rect::new(form.right().saturating_sub(8), form.y, 7, 1),
                "保存",
                primary,
                TriggersAction::Save,
            );
            let fields = form_specs(&draft);
            let rows = Rect::new(form.x, form.y + 1, form.w, form.h.saturating_sub(1));
            state.form_scroll.set_len(fields.len());
            state.form_scroll.set_viewport(rows.h);
            let offset = state.form_scroll.offset();
            let label_w = form::label_column_width(fields.iter().map(|(label, _)| *label));
            for (row, (label, control)) in
                fields.iter().enumerate().skip(offset).take(rows.h as usize)
            {
                let ry = rows.y + (row - offset) as u16;
                if ry >= rows.bottom() {
                    break;
                }
                view.print(rows.x, ry, label, st(p.muted));
                let control_rect =
                    Rect::new(rows.x + label_w, ry, rows.w.saturating_sub(label_w), 1);
                match control {
                    Control::Text(key) => {
                        let value = input_value(state, key).unwrap_or_default();
                        let display = if value.is_empty() {
                            match key {
                                TriggerInput::SendData => "十六进制字节".to_string(),
                                TriggerInput::SomeIpValues => "name=value; …".to_string(),
                                TriggerInput::PreFrames | TriggerInput::PostFrames => {
                                    "继承".to_string()
                                }
                                _ => "（空）".to_string(),
                            }
                        } else {
                            value.clone()
                        };
                        let width = match key {
                            TriggerInput::SendData
                            | TriggerInput::SomeIpValues
                            | TriggerInput::Signal
                            | TriggerInput::Key
                            | TriggerInput::DerivedId
                            | TriggerInput::SendFrame => control_rect.w.min(46),
                            _ => control_rect.w.min(24),
                        };
                        draw_trig_field(
                            view,
                            Rect::new(control_rect.x, ry, width, 1),
                            state,
                            key.clone(),
                            &display,
                            value.is_empty(),
                            p,
                            ticks,
                            &mut hits,
                        );
                    }
                    Control::Toggle(value, action) => {
                        let label = if *value { "是" } else { "否" };
                        let w = theme::checkbox_width(label).min(control_rect.w);
                        let rect = Rect::new(control_rect.x, ry, w, 1);
                        theme::render_checkbox(
                            view,
                            rect,
                            label,
                            *value,
                            Style::new()
                                .fg(if *value { p.accent } else { p.muted })
                                .bg(p.panel),
                            true,
                        );
                        hits.push((rect, Hit::Triggers(action.clone())));
                    }
                    Control::Select(value, action) => {
                        let label = format!("{value} ▾");
                        let w = (text_width(&label) + 2).min(control_rect.w);
                        let field = Rect::new(control_rect.x, ry, w, 1);
                        view.fill_bg(field, p.input);
                        view.outline(field, Line::thin(p.border));
                        view.print(
                            control_rect.x + 1,
                            ry,
                            &TableState::clip_text(&label, w.saturating_sub(2)),
                            Style::new().fg(p.accent).bold(),
                        );
                        hits.push((
                            Rect::new(control_rect.x, ry, w, 1),
                            Hit::Triggers(action.clone()),
                        ));
                    }
                }
            }
            if state.form_scroll.can_scroll() {
                state.form_scroll.draw_scrollbar(
                    view,
                    Rect::new(rows.right() - 1, rows.y, 1, rows.h),
                    &p.scrollbar_style(),
                );
            }
            let _ = draft_len;
        } else {
            view.print(
                rect.x + 2,
                limits_y.saturating_sub(1),
                "在上方点击添加，然后编辑规则的条件、动作和限制。",
                st(p.dim),
            );
        }

        // Global record/trigger limits row.
        form::footer_rule(view, rect, footer_rule_y, p);
        view.print(rect.x + 2, limits_y, "限制", st(p.muted));
        view.print(rect.x + 9, limits_y, "前置", st(p.muted));
        let pre_rect = Rect::new(rect.x + 13, limits_y, 7, 1);
        let pre_val = state.limits_pre.clone();
        draw_trig_field(
            view,
            pre_rect,
            state,
            TriggerInput::LimitPre,
            &pre_val,
            pre_val.is_empty(),
            p,
            ticks,
            &mut hits,
        );
        view.print(rect.x + 21, limits_y, "后置", st(p.muted));
        let post_rect = Rect::new(rect.x + 26, limits_y, 7, 1);
        let post_val = state.limits_post.clone();
        draw_trig_field(
            view,
            post_rect,
            state,
            TriggerInput::LimitPost,
            &post_val,
            post_val.is_empty(),
            p,
            ticks,
            &mut hits,
        );
        view.print(rect.x + 34, limits_y, "上限", st(p.muted));
        let cap_rect = Rect::new(rect.x + 38, limits_y, 8, 1);
        let cap_val = state.limits_cap.clone();
        draw_trig_field(
            view,
            cap_rect,
            state,
            TriggerInput::LimitCap,
            &cap_val,
            cap_val.is_empty(),
            p,
            ticks,
            &mut hits,
        );
        draw_trig_button(
            &mut hits,
            view,
            Rect::new(rect.x + 47, limits_y, 8, 1),
            "应用",
            btn,
            TriggersAction::ApplyLimits,
        );
        let _ = danger;
        if !state.error.is_empty() {
            form::footer_text(
                view,
                rect,
                footer_y,
                &format!("错误：{}", state.error),
                form::footer_error_style(p),
                p,
            );
        } else {
            form::footer_text(
                view,
                rect,
                footer_y,
                "编辑在保存后生效。外观规则会锁存，直到执行重置；除另有说明外，限制单位为 ms。",
                form::footer_hint_style(p),
                p,
            );
        }
        (hits, list_rect_out, form_rect_out)
    };
    ui.hits.extend(hits);
    ui.modal_list = list_rect;
    ui.modal_detail = form_rect;
}

fn condition_kind(cond: &TriggerCond) -> &'static str {
    match cond {
        TriggerCond::SignalCross { .. } => "signal",
        TriggerCond::IdPresent { .. } => "id",
        TriggerCond::ErrorFrame { .. } => "error",
        TriggerCond::CycleTimeout { .. } => "timeout",
        TriggerCond::FrFramePresent { .. } => "fr_frame",
        TriggerCond::FrSignalCross { .. } => "fr_signal",
        TriggerCond::PayloadMatch { .. } => "payload",
        TriggerCond::EthFlow { .. } => "eth_flow",
        TriggerCond::FrTimeout { .. } => "fr_timeout",
        TriggerCond::E2eIssue { .. } => "e2e",
        TriggerCond::SysVar { .. } => "sysvar",
        TriggerCond::DerivedSignal { .. } => "derived",
        TriggerCond::SomeIp { .. } => "someip",
    }
}
