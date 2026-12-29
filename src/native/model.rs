//! View models for the native Standard workspace panels.
//!
//! Everything here is a pure projection of [`App`]'s snapshot / window
//! configuration; stateful UI pieces (scroll offsets, selections, drafts)
//! stay in [`super::app`].

use canvat::{text_width, wrap_text};

use crate::app::App;
use crate::band::{Band, band_index};
use crate::bus::SubView;
use crate::observe::{SigKey, StateRule, ValueBar, ValueRow};

const STATE_BAND_COLUMNS: usize = 360;
pub const WRITE_UI_LINES: usize = 500;

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 3);
    for (i, &byte) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0F) as usize] as char);
    }
    out
}

pub(crate) fn hex_addr(id: u32, extended: bool) -> String {
    hex_id(id, extended)
}

fn hex_id(id: u32, extended: bool) -> String {
    if extended {
        format!("0x{id:08X}")
    } else {
        format!("0x{id:03X}")
    }
}

fn bus_name(app: &App, ch: u8) -> String {
    app.snap
        .channels
        .get(ch as usize)
        .map(|channel| channel.name.clone())
        .unwrap_or_else(|| format!("CAN{}", ch + 1))
}

fn signal_path(app: &App, key: &SigKey) -> Option<String> {
    let bus = app.key_bus(key)?;
    match key {
        SigKey::Can {
            cluster,
            id,
            ext,
            name,
        } => {
            let comm = app.can_comm(bus as usize)?;
            let frame = comm
                .frame_by_can_id(*cluster, *id)
                .into_iter()
                .find(|frame| {
                    matches!(
                        frame.address,
                        crate::model::FrameAddress::Can { extended, .. } if extended == *ext
                    )
                })?;
            let signal = comm.signal_by_name(frame, name).into_iter().next()?;
            Some(model_signal_path(comm, frame, signal))
        }
        SigKey::Fr {
            cluster,
            frame,
            name,
            ..
        } => {
            let comm = app.fr_comm(bus)?;
            let frame = comm.frame_by_name(*cluster, frame)?;
            let signal = comm.signal_by_name(frame, name).into_iter().next()?;
            Some(model_signal_path(comm, frame, signal))
        }
        SigKey::Eth {
            cluster,
            frame,
            name,
        } => {
            let comm = app.eth_comm(bus)?;
            let frame = comm.frame_by_name(*cluster, frame)?;
            let signal = comm.signal_by_name(frame, name).into_iter().next()?;
            Some(model_signal_path(comm, frame, signal))
        }
        SigKey::Derived { .. } => None,
    }
}

fn model_signal_path(
    comm: &crate::model::Comm,
    frame: &crate::model::Frame,
    signal: &crate::model::Signal,
) -> String {
    let mut parts = Vec::with_capacity(3);
    if !frame.name.is_empty() {
        parts.push(frame.name.clone());
    }
    if let Some(pdu) = comm.pdus.get(&signal.pdu)
        && !pdu.name.is_empty()
        && pdu.name != frame.name
    {
        parts.push(pdu.name.clone());
    }
    parts.push(signal.name.clone());
    parts.join(" / ")
}

fn signal_sub<'a>(app: &'a App, key: &SigKey) -> Option<&'a SubView> {
    app.snap.subs.iter().find(|sub| &sub.key == key)
}

fn row_address(app: &App, key: &SigKey) -> RowAddress {
    match key {
        SigKey::Can { id, ext, .. } => RowAddress {
            kind: "can",
            ch: app.key_bus(key).unwrap_or(0),
            id: *id,
            ext: *ext,
            frame: None,
        },
        SigKey::Fr { slot, .. } => RowAddress {
            kind: "fr",
            ch: app.key_bus(key).unwrap_or(0),
            id: u32::from(*slot),
            ext: false,
            frame: None,
        },
        SigKey::Eth { frame, .. } => RowAddress {
            kind: "eth",
            ch: app.key_bus(key).unwrap_or(0),
            id: 0,
            ext: false,
            frame: Some(frame.clone()),
        },
        SigKey::Derived { id, .. } => RowAddress {
            kind: "derived",
            ch: 0,
            id: 0,
            ext: false,
            frame: Some(id.clone()),
        },
    }
}

struct RowAddress {
    kind: &'static str,
    ch: u8,
    id: u32,
    ext: bool,
    frame: Option<String>,
}

fn signal_bus(app: &App, key: &SigKey) -> String {
    match key {
        SigKey::Can { id, name, .. }
            if *id == crate::app::EMITTED_ID_BASE | (crate::bus::SYSVAR_STREAM_ID as u32) =>
        {
            app.snap
                .sysvars
                .iter()
                .find(|variable| variable.def.name == *name)
                .map(|variable| variable.def.namespace.clone())
                .unwrap_or_else(|| "SysVar".to_string())
        }
        SigKey::Can { .. } => app
            .key_bus(key)
            .map(|ch| bus_name(app, ch))
            .unwrap_or_default(),
        SigKey::Fr { .. } => app
            .key_bus(key)
            .map(|bus| app.fr_bus_name(bus))
            .unwrap_or_default(),
        SigKey::Eth { .. } => app
            .key_bus(key)
            .map(|bus| app.eth_bus_label(bus))
            .unwrap_or_default(),
        SigKey::Derived { .. } => "Derived".to_string(),
    }
}

// ---------------------------------------------------------------------------
// Signal catalog (picker)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct CatalogSignal {
    pub key: SigKey,
    pub name: String,
    pub unit: String,
    pub min: f64,
    pub max: f64,
    pub initial: Option<f64>,
    pub comment: String,
    pub group: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CatalogMessage {
    pub id: u32,
    pub fd: bool,
    pub name: String,
    pub addr: String,
    pub ecu: String,
    pub comment: String,
    pub signals: Vec<CatalogSignal>,
}

#[derive(Clone, Debug)]
pub struct CatalogChannel {
    pub kind: &'static str,
    pub index: u8,
    pub name: String,
    pub messages: Vec<CatalogMessage>,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub channels: Vec<CatalogChannel>,
    pub derived: Vec<CatalogSignal>,
}

fn signal_group_name(comm: &crate::model::Comm, signal: &crate::model::Signal) -> Option<String> {
    signal
        .group
        .and_then(|group| comm.groups.get(&group))
        .map(|group| group.name.clone())
}

pub fn build_catalog(app: &App) -> Catalog {
    let mut channels = Vec::new();
    for (ch, channel) in app.snap.channels.iter().enumerate() {
        let Some(comm) = app.can_comm(ch) else {
            continue;
        };
        let Some(cluster) = app.snap.cluster_ids.can.get(ch).copied() else {
            continue;
        };
        let mut messages = Vec::new();
        for frame in comm.frames_in_cluster(crate::model::ClusterId(cluster)) {
            let crate::model::FrameAddress::Can { id, extended, fd } = frame.address else {
                continue;
            };
            let signals = comm
                .signals_in_frame(frame)
                .into_iter()
                .map(|signal| CatalogSignal {
                    key: app.can_key(ch as u8, id, extended, signal.name.clone()),
                    name: signal.name.clone(),
                    unit: signal.unit.clone(),
                    min: signal.min.unwrap_or(0.0),
                    max: signal.max.unwrap_or(0.0),
                    initial: signal.initial_physical(),
                    comment: signal.comment.clone(),
                    group: signal_group_name(comm, signal),
                })
                .collect();
            messages.push(CatalogMessage {
                id,
                fd,
                name: frame.name.clone(),
                addr: hex_id(id, extended),
                ecu: comm.frame_sender(frame).unwrap_or("").to_string(),
                comment: frame.comment.clone(),
                signals,
            });
        }
        messages.sort_by(|a, b| a.addr.cmp(&b.addr).then(a.name.cmp(&b.name)));
        channels.push(CatalogChannel {
            kind: "can",
            index: ch as u8,
            name: channel.name.clone(),
            messages,
        });
    }
    for bus in app.fr_buses.keys() {
        let Some(cluster) = app.snap.cluster_ids.fr.get(bus).copied() else {
            continue;
        };
        let comm = app.fr_comm(*bus);
        let mut messages = Vec::new();
        if let Some(comm) = comm {
            for frame in comm.frames_in_cluster(crate::model::ClusterId(cluster)) {
                let Some(slot) = frame.address.slot() else {
                    continue;
                };
                let signals = comm
                    .signals_in_frame(frame)
                    .into_iter()
                    .map(|signal| CatalogSignal {
                        key: app.fr_key(*bus, slot, frame.name.clone(), signal.name.clone()),
                        name: signal.name.clone(),
                        unit: signal.unit.clone(),
                        min: signal.min.unwrap_or(0.0),
                        max: signal.max.unwrap_or(0.0),
                        initial: signal.initial_physical(),
                        comment: signal.comment.clone(),
                        group: signal_group_name(comm, signal),
                    })
                    .collect();
                messages.push(CatalogMessage {
                    id: u32::from(slot),
                    fd: false,
                    name: frame.name.clone(),
                    addr: format!("slot {slot}"),
                    ecu: comm.frame_sender(frame).unwrap_or("").to_string(),
                    comment: String::new(),
                    signals,
                });
            }
        }
        messages.sort_by(|a, b| a.addr.cmp(&b.addr));
        channels.push(CatalogChannel {
            kind: "fr",
            index: *bus,
            name: app.fr_bus_name(*bus),
            messages,
        });
    }
    for bus in app.eth_buses.keys() {
        let Some(cluster) = app.snap.cluster_ids.eth.get(bus).copied() else {
            continue;
        };
        let comm = app.eth_comm(*bus);
        let mut messages = Vec::new();
        if let Some(comm) = comm {
            for frame in comm.frames_in_cluster(crate::model::ClusterId(cluster)) {
                let signals = comm
                    .signals_in_frame(frame)
                    .into_iter()
                    .map(|signal| CatalogSignal {
                        key: app.eth_key(*bus, frame.name.clone(), signal.name.clone()),
                        name: signal.name.clone(),
                        unit: signal.unit.clone(),
                        min: signal.min.unwrap_or(0.0),
                        max: signal.max.unwrap_or(0.0),
                        initial: signal.initial_physical(),
                        comment: signal.comment.clone(),
                        group: signal_group_name(comm, signal),
                    })
                    .collect();
                messages.push(CatalogMessage {
                    id: frame.id.0.min(u32::MAX as u64) as u32,
                    fd: false,
                    name: frame.name.clone(),
                    addr: format!("{:02X}", frame.id.0 % 256),
                    ecu: comm.frame_sender(frame).unwrap_or("").to_string(),
                    comment: String::new(),
                    signals,
                });
            }
        }
        messages.sort_by(|a, b| a.name.cmp(&b.name));
        channels.push(CatalogChannel {
            kind: "eth",
            index: *bus,
            name: app.eth_bus_label(*bus),
            messages,
        });
    }
    let derived = app
        .derived_defs
        .iter()
        .map(|def| CatalogSignal {
            key: SigKey::derived(&def.id, &def.name),
            name: def.name.clone(),
            unit: def.unit.clone(),
            min: 0.0,
            max: 0.0,
            initial: None,
            comment: String::new(),
            group: None,
        })
        .collect();
    Catalog { channels, derived }
}

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ValueCard {
    pub key: SigKey,
    pub label: String,
    pub name: String,
    pub bus: String,
    pub path: String,
    pub value: f64,
    pub has_value: bool,
    pub value_text: String,
    pub unit: String,
    pub raw: String,
    pub min: String,
    pub max: String,
    pub frac: f64,
    pub bands: Vec<Band>,
    pub bar: ValueBar,
}

impl ValueCard {
    pub fn band_slot(&self) -> Option<usize> {
        if !self.has_value {
            return None;
        }
        let index = band_index(&self.bands, self.value)?;
        Some(
            self.bands
                .get(index)
                .and_then(|band| band.color)
                .map(usize::from)
                .unwrap_or(index),
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct ValuesView {
    pub columns: u8,
    pub rows: Vec<ValueCard>,
}

pub fn values_view(app: &App, window: usize, query: &str) -> ValuesView {
    let Some(window_cfg) = app.values_windows.get(window) else {
        return ValuesView::default();
    };
    let needle = query.trim().to_lowercase();
    let rows = window_cfg
        .rows
        .iter()
        .map(|row| value_card(app, row))
        .filter(|card| {
            needle.is_empty()
                || card.label.to_lowercase().contains(&needle)
                || card.name.to_lowercase().contains(&needle)
                || card.bus.to_lowercase().contains(&needle)
                || card.path.to_lowercase().contains(&needle)
                || card.unit.to_lowercase().contains(&needle)
        })
        .collect();
    ValuesView {
        columns: window_cfg.columns.clamp(1, 2),
        rows,
    }
}

fn value_text_for(label: Option<&str>, value: f64, digits: usize) -> String {
    match label {
        Some(label) => label.to_string(),
        None => format!("{:.*}", digits, value),
    }
}

fn value_card(app: &App, row: &ValueRow) -> ValueCard {
    let RowAddress {
        kind,
        ch,
        id,
        ext,
        frame,
    } = row_address(app, &row.key);
    let name = row.key.name().to_string();
    let sub = signal_sub(app, &row.key);
    let (value, has_value, value_text, unit, raw, min, max, frac) = match sub {
        Some(sub) if sub.min <= sub.max => {
            let frac = match app.declared_range(&row.key) {
                Some((lo, hi)) if hi > lo => ((sub.latest - lo) / (hi - lo)).clamp(0.0, 1.0),
                _ if sub.max > sub.min => {
                    ((sub.latest - sub.min) / (sub.max - sub.min)).clamp(0.0, 1.0)
                }
                _ => 0.0,
            };
            (
                sub.latest,
                true,
                value_text_for(sub.label.as_deref(), sub.latest, row.digits),
                sub.unit.clone(),
                if kind == "derived" {
                    "-".to_string()
                } else {
                    sub.last_raw.to_string()
                },
                crate::dbc::fmt_decoded(&sub.type_tag, sub.min),
                crate::dbc::fmt_decoded(&sub.type_tag, sub.max),
                frac,
            )
        }
        _ => (
            0.0,
            false,
            "-".to_string(),
            String::new(),
            "-".to_string(),
            "-".to_string(),
            "-".to_string(),
            0.0,
        ),
    };
    let bands = row
        .band_set_id
        .as_ref()
        .and_then(|id| app.band_sets.iter().find(|set| &set.id == id))
        .map(|set| set.bands.clone())
        .unwrap_or_else(|| row.bands.clone());
    let _ = (ch, id, ext, frame);
    ValueCard {
        key: row.key.clone(),
        label: if row.label.is_empty() {
            name.clone()
        } else {
            row.label.clone()
        },
        name,
        bus: signal_bus(app, &row.key),
        path: signal_path(app, &row.key).unwrap_or_default(),
        value,
        has_value,
        value_text,
        unit,
        raw,
        min,
        max,
        frac,
        bands,
        bar: row.bar,
    }
}

// ---------------------------------------------------------------------------
// State tracker
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct StateBand {
    pub start: f64,
    pub end: f64,
    pub label: String,
    pub color: usize,
}

#[derive(Clone, Debug)]
pub struct StateRowView {
    pub key: SigKey,
    pub name: String,
    pub bus: String,
    pub path: String,
    pub unit: String,
    pub current: String,
    pub bands: Vec<StateBand>,
}

#[derive(Clone, Debug, Default)]
pub struct StateView {
    pub rows: Vec<StateRowView>,
}

pub fn state_view(app: &App, window: usize) -> StateView {
    let Some(window_cfg) = app.state_trackers.get(window) else {
        return StateView::default();
    };
    let tw = window_cfg.time_window_s.max(0.1);
    let right_s = app.plot_now_s();
    let left_s = (right_s - tw).max(0.0);
    let lo = (left_s * 1e6) as u64;
    let hi = (right_s * 1e6) as u64;
    let rows = window_cfg
        .signals
        .iter()
        .map(|signal| {
            let name = signal.key.name().to_string();
            let derived_rule = match &signal.key {
                SigKey::Derived { id, .. } if !window_cfg.rules.contains_key(&signal.key) => {
                    app.derived_rule(id)
                }
                _ => None,
            };
            let rule = window_cfg.rules.get(&signal.key).or(derived_rule.as_ref());
            let (current, bands) = match signal_sub(app, &signal.key) {
                Some(sub) => {
                    let held = sub.history.at(lo);
                    let samples = sub.history.window_columns(lo, hi, STATE_BAND_COLUMNS);
                    match rule {
                        Some(rule) => state_bands_custom(held, &samples, lo, hi, rule),
                        None => state_bands_from(held, &samples, lo, hi),
                    }
                }
                None => ("-".to_string(), Vec::new()),
            };
            StateRowView {
                key: signal.key.clone(),
                name,
                bus: signal_bus(app, &signal.key),
                path: signal_path(app, &signal.key).unwrap_or_default(),
                unit: signal_sub(app, &signal.key)
                    .map(|sub| sub.unit.clone())
                    .unwrap_or_default(),
                current,
                bands,
            }
        })
        .collect();
    StateView { rows }
}

fn state_label(v: f64) -> String {
    format!("{v}")
}

fn state_bands_from(
    held: Option<f64>,
    samples: &[(u64, f64)],
    lo: u64,
    hi: u64,
) -> (String, Vec<StateBand>) {
    let span = hi.saturating_sub(lo).max(1);
    let mut values = [None::<f64>; STATE_BAND_COLUMNS];
    let mut last_quantized: Option<(f64, f64)> = None;
    for &(t, v) in samples {
        let idx = (((t.saturating_sub(lo)) as u128 * STATE_BAND_COLUMNS as u128 / span as u128)
            as usize)
            .min(STATE_BAND_COLUMNS - 1);
        let q = match last_quantized {
            Some((raw, q)) if raw == v => q,
            _ => {
                let q = crate::state_seg::quantize(v);
                last_quantized = Some((v, q));
                q
            }
        };
        values[idx] = Some(q);
    }
    let mut last = held.map(crate::state_seg::quantize);
    for slot in &mut values {
        if let Some(v) = *slot {
            last = Some(v);
        } else {
            *slot = last;
        }
    }
    let mut bands = Vec::new();
    let mut open: Option<(f64, usize)> = None;
    for (i, slot) in values.iter().enumerate() {
        let value = *slot;
        match open {
            Some((open_value, _)) if Some(open_value) == value => {}
            Some((open_value, start)) => {
                bands.push(StateBand {
                    start: start as f64 / STATE_BAND_COLUMNS as f64,
                    end: i as f64 / STATE_BAND_COLUMNS as f64,
                    label: state_label(open_value),
                    color: 0,
                });
                open = value.map(|v| (v, i));
            }
            None => open = value.map(|v| (v, i)),
        }
    }
    if let Some((value, start)) = open {
        bands.push(StateBand {
            start: start as f64 / STATE_BAND_COLUMNS as f64,
            end: 1.0,
            label: state_label(value),
            color: 0,
        });
    }
    let mut seen: Vec<String> = Vec::new();
    for band in &mut bands {
        let slot = seen
            .iter()
            .position(|label| *label == band.label)
            .unwrap_or_else(|| {
                seen.push(band.label.clone());
                seen.len() - 1
            });
        band.color = slot % 8;
    }
    let current = last.map(state_label).unwrap_or_else(|| "-".to_string());
    (current, bands)
}

fn state_bands_custom(
    held: Option<f64>,
    samples: &[(u64, f64)],
    lo: u64,
    hi: u64,
    rule: &StateRule,
) -> (String, Vec<StateBand>) {
    let span = hi.saturating_sub(lo).max(1);
    let mut values = [None::<f64>; STATE_BAND_COLUMNS];
    for &(t, v) in samples {
        let idx = (((t.saturating_sub(lo)) as u128 * STATE_BAND_COLUMNS as u128 / span as u128)
            as usize)
            .min(STATE_BAND_COLUMNS - 1);
        values[idx] = Some(v);
    }
    let mut last = held;
    for slot in &mut values {
        if let Some(v) = *slot {
            last = Some(v);
        } else {
            *slot = last;
        }
    }
    let mut bands = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    for (i, slot) in values.iter().enumerate() {
        let band = slot.map(|v| rule.band(v));
        match open {
            Some((open_band, _)) if Some(open_band) == band => {}
            Some((open_band, start)) => {
                bands.push(StateBand {
                    start: start as f64 / STATE_BAND_COLUMNS as f64,
                    end: i as f64 / STATE_BAND_COLUMNS as f64,
                    label: rule.label(open_band),
                    color: rule.color(open_band),
                });
                open = band.map(|band| (band, i));
            }
            None => open = band.map(|band| (band, i)),
        }
    }
    if let Some((open_band, start)) = open {
        bands.push(StateBand {
            start: start as f64 / STATE_BAND_COLUMNS as f64,
            end: 1.0,
            label: rule.label(open_band),
            color: rule.color(open_band),
        });
    }
    let current = last
        .map(|v| rule.label(rule.band(v)))
        .unwrap_or_else(|| "-".to_string());
    (current, bands)
}

// ---------------------------------------------------------------------------
// Trace
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct TraceRow {
    pub t_us: u64,
    pub bus: u8,
    pub bus_name: String,
    pub kind: &'static str,
    pub addr: String,
    pub id: u32,
    pub extended: bool,
    pub name: String,
    pub dir: &'static str,
    pub len: u8,
    pub data: String,
    pub fd: bool,
    pub brs: bool,
    /// Ethernet flow identity for `kind == "eth"` rows; input filters with
    /// `ETH…` tokens match the full flow (VLAN/MACs/ethertype/length).
    pub eth: Option<crate::aggregate::EthFlowKey>,
}

#[derive(Clone, Debug)]
struct TraceToken {
    field: Option<String>,
    value: String,
    negate: bool,
}

fn parse_trace_query(query: &str) -> Vec<TraceToken> {
    let mut raw = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in query.chars() {
        if ch == '"' {
            quoted = !quoted;
        } else if ch.is_whitespace() && !quoted {
            if !current.is_empty() {
                raw.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        raw.push(current);
    }
    raw.into_iter()
        .map(|token| {
            let negate = token.len() > 1 && token.starts_with('-');
            let body = if negate { &token[1..] } else { token.as_str() };
            match body.find(':') {
                Some(at) if at > 0 => TraceToken {
                    field: Some(body[..at].to_ascii_lowercase()),
                    value: body[at + 1..].to_string(),
                    negate,
                },
                _ => TraceToken {
                    field: None,
                    value: body.to_string(),
                    negate,
                },
            }
        })
        .collect()
}

fn trace_token_matches(row: &TraceRow, token: &TraceToken) -> bool {
    let value = token.value.trim();
    let lower = value.to_ascii_lowercase();
    let hit = match token.field.as_deref() {
        Some("id") => {
            let digits = value.trim_start_matches("0x").trim_start_matches("0X");
            u32::from_str_radix(digits, 16).is_ok_and(|id| id == row.id)
        }
        Some("bus") => {
            if value.chars().all(|c| c.is_ascii_digit()) && !value.is_empty() {
                value.parse::<u8>().is_ok_and(|bus| bus == row.bus)
            } else {
                row.bus_name.to_lowercase().contains(&lower)
            }
        }
        Some("dir") => row.dir.eq_ignore_ascii_case(value),
        Some("name") => row.name.to_lowercase().contains(&lower),
        Some("addr") => row.addr.to_lowercase().contains(&lower),
        Some("data") => {
            let needle = value.to_ascii_uppercase().replace(' ', "");
            needle.is_empty()
                || row
                    .data
                    .to_ascii_uppercase()
                    .replace(' ', "")
                    .contains(&needle)
        }
        Some("kind") => row.kind.eq_ignore_ascii_case(value),
        _ => {
            let needle = if token.field.is_none() {
                lower
            } else {
                format!(
                    "{}:{}",
                    token.field.as_deref().unwrap_or_default(),
                    value.to_ascii_lowercase()
                )
            };
            needle.is_empty()
                || row.name.to_lowercase().contains(&needle)
                || row.bus_name.to_lowercase().contains(&needle)
                || row.addr.to_lowercase().contains(&needle)
                || row.dir.to_lowercase() == needle
                || format!("0x{:x}", row.id).contains(&needle)
                || row.data.to_lowercase().contains(&needle)
        }
    };
    if token.negate { !hit } else { hit }
}

pub fn trace_matches(row: &TraceRow, query: &str) -> bool {
    let tokens = parse_trace_query(query);
    tokens.iter().all(|token| trace_token_matches(row, token))
}

/// Snapshot fingerprint for the cached trace row vector.
pub fn trace_fingerprint(
    app: &App,
    query: &str,
) -> (u64, u64, u64, u64, usize, usize, usize, String) {
    let snap = &app.snap;
    (
        snap.frame_counter,
        snap.trace.head_loss().0,
        snap.fr_trace.len() as u64 ^ (snap.fr_trace.dropped().rotate_left(17)),
        snap.eth_trace.len() as u64,
        snap.trace.len(),
        snap.fr_trace.len(),
        snap.eth_trace.len(),
        query.to_string(),
    )
}

/// Builds the newest-first merged Trace row list. `limit` caps the displayed
/// rows to keep a 50k ring responsive while still exposing the newest data.
pub fn build_trace_rows(app: &App, query: &str, limit: usize) -> Vec<TraceRow> {
    let snap = &app.snap;
    let mut out: Vec<TraceRow> = Vec::new();
    let mut can = snap.trace.iter().rev().peekable();
    let mut fr = snap.fr_trace.iter().rev().peekable();
    let mut eth = snap.eth_trace.iter_rev().peekable();
    while out.len() < limit {
        let next = [
            can.peek().map(|f| f.t_us),
            fr.peek().map(|r| r.t_us),
            eth.peek().map(|f| f.t_us),
        ];
        let Some(t_us) = next
            .iter()
            .enumerate()
            .filter_map(|(kind, t)| t.map(|t| (t, kind)))
            .max_by_key(|&(t, kind)| (t, kind))
            .map(|(t, _)| t)
        else {
            break;
        };
        // Ties go to CAN, then FlexRay, then Ethernet; each source advances
        // one row per loop so stable ordering does not drop frames.
        let pick_can = can.peek().is_some_and(|f| f.t_us == t_us);
        let row = if pick_can {
            let f = can.next().expect("peeked");
            TraceRow {
                t_us: f.t_us,
                bus: f.channel,
                bus_name: bus_name(app, f.channel),
                kind: "can",
                addr: hex_id(f.id, f.extended),
                id: f.id,
                extended: f.extended,
                name: app
                    .snap
                    .channels
                    .get(f.channel as usize)
                    .and_then(|channel| channel.dbc.as_ref())
                    .and_then(|db| db.message_name(f.id))
                    .map(str::to_string)
                    .unwrap_or_default(),
                dir: if f.dir == crate::can::frame::Direction::Tx {
                    "Tx"
                } else {
                    "Rx"
                },
                len: f.len,
                data: hex(f.payload()),
                fd: f.is_fd(),
                brs: f.brs(),
                eth: None,
            }
        } else if fr.peek().is_some_and(|r| r.t_us == t_us) {
            let r = fr.next().expect("peeked");
            TraceRow {
                t_us: r.t_us,
                bus: r.bus,
                bus_name: app.fr_bus_name(r.bus),
                kind: "fr",
                addr: format!("slot {}", r.slot),
                id: u32::from(r.slot),
                extended: false,
                name: app.fr_row_name(r).unwrap_or("").to_string(),
                dir: "Rx",
                len: r.payload.len().min(u8::MAX as usize) as u8,
                data: hex(&r.payload),
                fd: false,
                brs: false,
                eth: None,
            }
        } else if let Some(f) = eth.next() {
            let eth_key = crate::aggregate::EthFlowKey::of_frame(f);
            TraceRow {
                t_us: f.t_us,
                bus: f.bus,
                bus_name: app.eth_bus_label(f.bus),
                kind: "eth",
                addr: format!("0x{:04X}", f.ethertype),
                id: u32::from(f.ethertype),
                extended: false,
                name: app.eth_flow_name(&eth_key),
                dir: if f.dir == crate::can::frame::Direction::Tx {
                    "Tx"
                } else {
                    "Rx"
                },
                len: f.payload.len().min(u8::MAX as usize) as u8,
                data: hex(&f.payload),
                fd: false,
                brs: false,
                eth: Some(eth_key),
            }
        } else {
            break;
        };
        if trace_matches(&row, query) {
            out.push(row);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Messages / Statistics / Bus load / Spec / Write / SOME/IP
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct MessageSignalRow {
    pub name: String,
    pub value: String,
    pub raw: i64,
    pub unit: String,
    pub label: Option<String>,
}

#[derive(Clone, Debug)]
pub struct MessageRow {
    pub key: String,
    pub kind: &'static str,
    /// Ethernet flow identity for `kind == "eth"` rows, used by input filters.
    pub eth: Option<crate::aggregate::EthFlowKey>,
    pub addr: String,
    pub bus: u8,
    pub bus_name: String,
    pub id: u32,
    pub extended: bool,
    pub name: String,
    pub count: u64,
    pub cycle_ms: f64,
    pub len: u8,
    pub data: String,
    /// CAN payload change mask: bit `i` marks byte `i` changed against the
    /// previous frame. Always zero for FlexRay/Ethernet rows.
    pub changed_mask: u64,
    pub signal_count: usize,
    pub signals: Vec<MessageSignalRow>,
    pub e2e: Option<String>,
}

pub fn messages(app: &App, query: &str) -> Vec<MessageRow> {
    let snap = &app.snap;
    let needle = query.trim().to_lowercase();
    let mut rows = Vec::new();
    for m in &snap.aggs {
        let key = format!("can:{}:{}:{}", m.channel, m.id, m.extended);
        let name = snap
            .model_frames
            .get(&(m.channel, m.id, m.extended))
            .map(|frame| frame.name.clone())
            .or_else(|| {
                snap.channels
                    .get(m.channel as usize)
                    .and_then(|channel| channel.dbc.as_ref())
                    .and_then(|db| db.message_name(m.id))
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let signal_count = if m.flags.contains(crate::can::frame::FrameFlags::ERROR)
            || m.flags.contains(crate::can::frame::FrameFlags::RTR)
        {
            0
        } else {
            snap.model_frames
                .get(&(m.channel, m.id, m.extended))
                .map(|frame| frame.signal_count)
                .unwrap_or_else(|| {
                    snap.channels
                        .get(m.channel as usize)
                        .and_then(|channel| channel.dbc.as_ref())
                        .and_then(|db| db.messages.get(&(m.id, m.extended)))
                        .map(|message| message.signals.len())
                        .unwrap_or(0)
                })
        };
        let signals = if app.expanded_messages.contains(&key) {
            snap.expanded_signals
                .get(&key)
                .map(|rows| {
                    rows.iter()
                        .map(|row| MessageSignalRow {
                            name: row.name.clone(),
                            value: row.value.clone(),
                            raw: row.raw,
                            unit: row.unit.clone(),
                            label: row.label.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let e2e = snap.e2e.get(&(m.channel, m.id, m.extended)).map(e2e_text);
        rows.push(MessageRow {
            key,
            kind: "can",
            addr: hex_id(m.id, m.extended),
            bus: m.channel,
            bus_name: bus_name(app, m.channel),
            id: m.id,
            extended: m.extended,
            name,
            count: m.count,
            cycle_ms: m.cycle_us / 1000.0,
            len: m.len,
            data: hex(m.payload()),
            changed_mask: m.changed_mask,
            signal_count,
            signals,
            e2e,
            eth: None,
        });
    }
    for m in &snap.fr_aggs {
        let name = App::fr_frame_name(m).to_string();
        let occupant = match &m.occupant {
            crate::aggregate::FrOccupant::Frame(index) => format!("f{index}"),
            crate::aggregate::FrOccupant::Logged(name) => format!("l:{name}"),
            crate::aggregate::FrOccupant::Unknown => "u".to_string(),
        };
        let key = format!("fr:{}:{}:{}", m.bus, m.slot, occupant);
        let frame_ix = app.fr_described_frame(m);
        let frame_db = app.fr_db(m.bus);
        let signal_count = snap
            .fr_model_frames
            .get(&(m.bus, m.slot))
            .map(|frame| frame.signal_count)
            .unwrap_or_else(|| {
                frame_ix
                    .and_then(|ix| frame_db.map(|db| db.signal_names(ix).len()))
                    .unwrap_or(0)
            });
        let signals = if app.expanded_messages.contains(&key) {
            snap.expanded_signals
                .get(&key)
                .map(|rows| {
                    rows.iter()
                        .map(|row| MessageSignalRow {
                            name: row.name.clone(),
                            value: row.value.clone(),
                            raw: row.raw,
                            unit: row.unit.clone(),
                            label: row.label.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        rows.push(MessageRow {
            key,
            kind: "fr",
            addr: format!("slot {}", m.slot),
            bus: m.bus,
            bus_name: app.fr_bus_name(m.bus),
            id: u32::from(m.slot),
            extended: false,
            name: if name.is_empty() {
                format!("slot {}", m.slot)
            } else {
                name
            },
            count: m.count,
            cycle_ms: m.cycle_us / 1000.0,
            len: m.payload.len().min(u8::MAX as usize) as u8,
            data: hex(&m.payload),
            changed_mask: 0,
            signal_count,
            signals,
            e2e: snap.fr_e2e.get(&(m.bus, m.slot)).map(e2e_text),
            eth: None,
        });
    }
    for a in &snap.eth_aggs {
        let vlan = a
            .key
            .vlan
            .map(|vlan| format!("VLAN {vlan}  "))
            .unwrap_or_default();
        let key = a.key.message_key();
        let flow = a.key.flow();
        let matched = app.eth_buses.get(&a.key.bus).and_then(|config| {
            match config.match_flow(&flow, app.eth_length_includes_header) {
                crate::eth::db::EthMatch::Unique(index) => config.frames.get(index),
                _ => None,
            }
        });
        let signal_count = matched
            .map(|frame| {
                snap.eth_model_frames
                    .get(&frame.name)
                    .map(|model| model.signal_count)
                    .unwrap_or_else(|| frame.pdus.iter().map(|pdu| pdu.signals.len()).sum())
            })
            .unwrap_or(0);
        let signals = if app.expanded_messages.contains(&key) {
            snap.expanded_signals
                .get(&key)
                .map(|rows| {
                    rows.iter()
                        .map(|row| MessageSignalRow {
                            name: row.name.clone(),
                            value: row.value.clone(),
                            raw: row.raw,
                            unit: row.unit.clone(),
                            label: row.label.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        rows.push(MessageRow {
            key,
            kind: "eth",
            addr: format!("0x{:04X}", a.key.ethertype),
            bus: a.key.bus,
            bus_name: app.eth_bus_label(a.key.bus),
            id: u32::from(a.key.ethertype),
            extended: false,
            name: format!("{vlan}{}", app.eth_flow_name(&a.key)),
            count: a.count,
            cycle_ms: a.cycle_us / 1000.0,
            len: a.key.len.min(u8::MAX as usize) as u8,
            data: String::new(),
            changed_mask: 0,
            signal_count,
            signals,
            e2e: matched.and_then(|frame| snap.eth_e2e.get(&frame.name).map(e2e_text)),
            eth: Some(a.key),
        });
    }
    rows.sort_by_key(|row| {
        let order = match row.kind {
            "can" => 0,
            "fr" => 1,
            _ => 2,
        };
        (order, row.bus, row.id)
    });
    if needle.is_empty() {
        return rows;
    }
    rows.retain(|row| {
        row.name.to_lowercase().contains(&needle)
            || row.addr.to_lowercase().contains(&needle)
            || row.bus_name.to_lowercase().contains(&needle)
            || row.data.to_lowercase().contains(&needle)
            || row.key.to_lowercase().contains(&needle)
            || format!("0x{:x}", row.id).contains(&needle)
    });
    rows
}

fn e2e_text(e2e: &crate::bus::E2eView) -> String {
    format!(
        "E2E p{} ctr {} gaps {} jumps {} crc {}/{} fail {}",
        e2e.profile,
        e2e.counter
            .map(|c| c.to_string())
            .unwrap_or_else(|| "-".to_string()),
        e2e.gaps,
        e2e.jumps,
        e2e.crc_ok
            .map(|ok| if ok { "ok" } else { "bad" }.to_string())
            .unwrap_or_else(|| "-".to_string()),
        e2e.crc_checked,
        e2e.crc_fail
    )
}

#[derive(Clone, Debug)]
pub struct StatsRow {
    pub label: String,
    pub bus: String,
    pub count: u64,
    pub min_ms: String,
    pub avg_ms: String,
    pub max_ms: String,
    pub jitter_ms: String,
    pub share: String,
    pub len: u8,
}

pub fn stats_rows(app: &App) -> Vec<StatsRow> {
    let snap = &app.snap;
    let total_frames: u64 = snap
        .aggs
        .iter()
        .map(|agg| agg.count)
        .chain(snap.fr_aggs.iter().map(|agg| agg.count))
        .chain(snap.eth_aggs.iter().map(|agg| agg.count))
        .sum();
    let share_text = |count: u64| {
        format!(
            "{:.1}%",
            if total_frames > 0 {
                count as f64 / total_frames as f64 * 100.0
            } else {
                0.0
            }
        )
    };
    let ms = |value: f64, count: u64| {
        if count >= 2 {
            format!("{:.2}", value / 1000.0)
        } else {
            "-".to_string()
        }
    };
    let mut rows = Vec::new();
    for agg in &snap.aggs {
        let name = snap
            .model_frames
            .get(&(agg.channel, agg.id, agg.extended))
            .map(|frame| frame.name.as_str())
            .or_else(|| {
                snap.channels
                    .get(agg.channel as usize)
                    .and_then(|channel| channel.dbc.as_ref())
                    .and_then(|db| db.message_name(agg.id))
            })
            .unwrap_or("-");
        rows.push(StatsRow {
            label: format!("{}  {name}", hex_id(agg.id, agg.extended)),
            bus: bus_name(app, agg.channel),
            count: agg.count,
            min_ms: ms(agg.min_us, agg.count),
            avg_ms: ms(agg.cycle_us, agg.count),
            max_ms: ms(agg.max_us, agg.count),
            jitter_ms: ms(agg.jitter_us, agg.count),
            share: share_text(agg.count),
            len: agg.len,
        });
    }
    for agg in &snap.fr_aggs {
        let name = App::fr_frame_name(agg);
        rows.push(StatsRow {
            label: format!(
                "slot {}  {}",
                agg.slot,
                if name.is_empty() { "-" } else { name }
            ),
            bus: app.fr_bus_name(agg.bus),
            count: agg.count,
            min_ms: ms(agg.min_us, agg.count),
            avg_ms: ms(agg.cycle_us, agg.count),
            max_ms: ms(agg.max_us, agg.count),
            jitter_ms: ms(agg.jitter_us, agg.count),
            share: share_text(agg.count),
            len: agg.payload.len().min(u8::MAX as usize) as u8,
        });
    }
    for agg in &snap.eth_aggs {
        let vlan = agg
            .key
            .vlan
            .map(|vlan| format!("VLAN {vlan}  "))
            .unwrap_or_default();
        rows.push(StatsRow {
            label: format!("{vlan}{}", app.eth_flow_name(&agg.key)),
            bus: app.eth_bus_label(agg.key.bus),
            count: agg.count,
            min_ms: ms(agg.min_us, agg.count),
            avg_ms: ms(agg.cycle_us, agg.count),
            max_ms: ms(agg.max_us, agg.count),
            jitter_ms: ms(agg.jitter_us, agg.count),
            share: share_text(agg.count),
            len: agg.key.len.min(u8::MAX as usize) as u8,
        });
    }
    rows
}

#[derive(Clone, Debug)]
pub struct BusStatRowView {
    pub label: String,
    pub current: String,
    pub min: String,
    pub max: String,
    pub avg: String,
}

#[derive(Clone, Debug)]
pub struct BusStatsView {
    pub name: String,
    pub kbps: u32,
    pub load_now: f64,
    pub load_history: Vec<f64>,
    pub rows: Vec<BusStatRowView>,
}

pub fn bus_stats(app: &App) -> Vec<BusStatsView> {
    let snap = &app.snap;
    snap.bus_loads
        .iter()
        .enumerate()
        .filter_map(|(index, load)| {
            let channel = snap.channels.get(index)?;
            Some(BusStatsView {
                name: channel.name.clone(),
                kbps: channel.bitrate_kbps,
                load_now: load.load(),
                load_history: load.history().map(|(_, value)| value).collect(),
                rows: bus_stat_rows(load),
            })
        })
        .collect()
}

fn bus_stat_rows(load: &crate::load::BusLoad) -> Vec<BusStatRowView> {
    use crate::load::FrameClass;
    let pct = |v: f64| format!("{:.2}", v * 100.0);
    let opt_pct = |v: Option<f64>| v.map(pct).unwrap_or_else(|| "-".to_string());
    let num = |v: f64| format!("{v:.0}");
    let opt_num = |v: Option<f64>| v.map(num).unwrap_or_else(|| "-".to_string());
    let ms = |v: f64| format!("{:.3}", v / 1000.0);
    let opt_ms = |v: Option<u64>| v.map(|v| ms(v as f64)).unwrap_or_else(|| "-".to_string());
    let mut rows = Vec::new();
    let (min, max, avg) = load.load_stats();
    rows.push(BusStatRowView {
        label: "Busload [%]".to_string(),
        current: pct(load.load()),
        min: opt_pct(min),
        max: opt_pct(max),
        avg: opt_pct(avg),
    });
    let (last, min, max, avg) = load.send_dist_us();
    rows.push(BusStatRowView {
        label: "Min. Send Dist. [ms]".to_string(),
        current: opt_ms(last),
        min: opt_ms(min),
        max: opt_ms(max),
        avg: avg.map(ms).unwrap_or_else(|| "-".to_string()),
    });
    rows.push(BusStatRowView {
        label: "Bursts [total]".to_string(),
        current: load.bursts_total().to_string(),
        min: "-".into(),
        max: "-".into(),
        avg: "-".into(),
    });
    let (last, min, max, avg) = load.burst_time_us();
    rows.push(BusStatRowView {
        label: "Burst Time [ms]".to_string(),
        current: ms(last as f64),
        min: opt_ms(min),
        max: opt_ms(max),
        avg: avg.map(ms).unwrap_or_else(|| "-".to_string()),
    });
    let (cur, min, max, avg) = load.frames_per_burst();
    rows.push(BusStatRowView {
        label: "Frames per Burst".to_string(),
        current: cur.to_string(),
        min: min
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".to_string()),
        max: max
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".to_string()),
        avg: avg
            .map(|v| format!("{v:.1}"))
            .unwrap_or_else(|| "-".to_string()),
    });
    for (label, class) in [
        ("Std. Data", FrameClass::StdData),
        ("Ext. Data", FrameClass::ExtData),
        ("Std. Remote", FrameClass::StdRemote),
        ("Ext. Remote", FrameClass::ExtRemote),
    ] {
        let (min, max, avg) = load.rate_stats(class);
        rows.push(BusStatRowView {
            label: format!("{label} [n/s]"),
            current: num(load.class_rate(class)),
            min: opt_num(min),
            max: opt_num(max),
            avg: opt_num(avg),
        });
        rows.push(BusStatRowView {
            label: format!("{label} [total]"),
            current: load.class_total(class).to_string(),
            min: "-".into(),
            max: "-".into(),
            avg: "-".into(),
        });
    }
    let (min, max, avg) = load.rate_stats(FrameClass::Error);
    rows.push(BusStatRowView {
        label: "Errorframes [n/s]".to_string(),
        current: num(load.class_rate(FrameClass::Error)),
        min: opt_num(min),
        max: opt_num(max),
        avg: opt_num(avg),
    });
    rows.push(BusStatRowView {
        label: "Errorframes [total]".to_string(),
        current: load.errors.to_string(),
        min: "-".into(),
        max: "-".into(),
        avg: "-".into(),
    });
    rows
}

#[derive(Clone, Debug)]
pub struct SpecRowView {
    pub name: String,
    pub addr: String,
    pub bus: String,
    pub rule: &'static str,
    pub declared: String,
    pub measured: String,
    pub count: u64,
    pub first: String,
    pub last: String,
}

pub fn spec_rows(app: &App) -> Vec<SpecRowView> {
    app.spec_rows()
        .into_iter()
        .map(|row| SpecRowView {
            name: row.name,
            addr: row.addr,
            bus: row.bus,
            rule: row.kind.label(),
            declared: crate::spec::qty(row.kind, row.declared),
            measured: crate::spec::qty(row.kind, row.measured),
            count: row.count,
            first: format!("{:.3} s", row.first_t_us as f64 / 1e6),
            last: format!("{:.3} s", row.last_t_us as f64 / 1e6),
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct WriteRow {
    pub wall_us: u64,
    pub kind: &'static str,
    pub text: String,
}

pub fn write_rows(app: &App) -> Vec<WriteRow> {
    app.snap
        .write
        .iter()
        .rev()
        .take(WRITE_UI_LINES)
        .rev()
        .map(|line| WriteRow {
            wall_us: line.wall_us,
            kind: match line.kind {
                crate::bus::WriteKind::Script => "script",
                crate::bus::WriteKind::Info => "info",
                crate::bus::WriteKind::Warning => "warn",
                crate::bus::WriteKind::Error => "error",
            },
            text: line.text.clone(),
        })
        .collect()
}

fn write_kind_matches(kind: &str, token: &str) -> bool {
    match token {
        "warn" | "warning" => kind == "warn",
        "err" | "error" => kind == "error",
        "info" | "information" => kind == "info",
        "script" => kind == "script",
        "all" | "any" => true,
        _ => false,
    }
}

/// Filters Write lines for the panel's search row / export: tokens are ANDed,
/// `kind:<name[,name]>` selects classes, a bare token matches kind aliases or
/// the payload text, and a leading `-` negates the token. Empty means all.
pub fn write_row_matches(row: &WriteRow, query: &str) -> bool {
    for raw in query.split_whitespace() {
        let (negate, token) = raw
            .strip_prefix('-')
            .map_or((false, raw), |rest| (true, rest));
        if token.is_empty() {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        let hit = if let Some(kinds) = lower.strip_prefix("kind:") {
            kinds
                .split(',')
                .filter(|part| !part.trim().is_empty())
                .any(|part| write_kind_matches(row.kind, part.trim()))
        } else {
            write_kind_matches(row.kind, &lower) || row.text.to_ascii_lowercase().contains(&lower)
        };
        if hit == negate {
            return false;
        }
    }
    true
}

pub fn write_rows_filtered(app: &App, query: &str) -> Vec<WriteRow> {
    write_rows(app)
        .into_iter()
        .filter(|row| write_row_matches(row, query))
        .collect()
}

/// Formats one Write row into display lines wrapped to `width` cells. The
/// timestamp prefix is drawn on the first line only; continuation lines align
/// under the message text. Every display line remains part of the same log
/// row for filtering, copy, jump and export.
pub fn write_wrapped_lines(wall_us: u64, text: &str, width: u16) -> Vec<String> {
    let total_ms = wall_us / 1000;
    let h = (total_ms / 3_600_000) % 24;
    let m = (total_ms / 60_000) % 60;
    let s = (total_ms / 1000) % 60;
    let ms = total_ms % 1000;
    let prefix = format!(" {h:02}:{m:02}:{s:02}.{ms:03}  ");
    let width = width.max(1);
    if text.is_empty() {
        return vec![prefix.trim_end().to_string()];
    }
    let prefix_width = text_width(&prefix) as u16;
    if width <= prefix_width {
        let full = format!("{prefix}{text}");
        let parts = wrap_text(&full, width);
        return if parts.is_empty() { vec![full] } else { parts };
    }
    let parts = wrap_text(text, width - prefix_width);
    if parts.is_empty() {
        return vec![prefix.trim_end().to_string()];
    }
    let indent = " ".repeat(usize::from(prefix_width));
    parts
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            if index == 0 {
                format!("{prefix}{part}")
            } else {
                format!("{indent}{part}")
            }
        })
        .collect()
}

/// Distinct `0x…` hexadecimal ids mentioned in a Write line, in order.
pub fn write_hex_ids(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index + 2 < bytes.len() {
        if bytes[index] == b'0' && matches!(bytes[index + 1], b'x' | b'X') {
            let start = index + 2;
            let mut end = start;
            while end < bytes.len() && (bytes[end] as char).is_ascii_hexdigit() {
                end += 1;
            }
            if end > start
                && let Ok(id) = u32::from_str_radix(&text[start..end], 16)
                && !out.contains(&id)
            {
                out.push(id);
            }
            index = end.max(index + 2);
        } else {
            index += 1;
        }
    }
    out
}

fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// Serialises the currently filtered Write rows to CSV with local wall time,
/// class and message text (RFC 4180 quoting).
pub fn write_log_csv(rows: &[WriteRow]) -> String {
    let mut out = String::from("wall_time,kind,text\n");
    for row in rows {
        let total_ms = row.wall_us / 1000;
        let h = (total_ms / 3_600_000) % 24;
        let m = (total_ms / 60_000) % 60;
        let s = (total_ms / 1000) % 60;
        let ms = total_ms % 1000;
        out.push_str(&format!(
            "{h:02}:{m:02}:{s:02}.{ms:03},{},{}\n",
            row.kind,
            csv_field(&row.text)
        ));
    }
    out
}

#[derive(Clone, Debug)]
pub struct SomeIpRow {
    pub t_us: u64,
    pub bus: u8,
    pub dir: &'static str,
    pub service: u16,
    pub method: u16,
    pub kind: u8,
    pub src: String,
    pub dst: String,
    pub fields: String,
    pub sd: String,
}

pub fn someip_rows(app: &App) -> Vec<SomeIpRow> {
    app.snap
        .someip
        .iter()
        .rev()
        .map(|event| {
            let mut fields: Vec<String> = event
                .decoded
                .iter()
                .map(|value| {
                    if value.text.is_empty() {
                        format!(
                            "{}={}",
                            value.name,
                            value.numeric.map(|v| v.to_string()).unwrap_or_default()
                        )
                    } else {
                        format!("{}={}", value.name, value.text)
                    }
                })
                .collect();
            if fields.is_empty() && !event.payload.is_empty() {
                fields.push(hex(&event.payload));
            }
            if let Some(error) = &event.decode_error {
                fields.push(format!("({error})"));
            }
            let sd = event
                .sd
                .as_ref()
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| {
                            let kind = match entry.kind {
                                0x01 => "offer",
                                0x06 => "subscribe",
                                0x07 => "ack",
                                _ => "entry",
                            };
                            match entry.eventgroup {
                                Some(group) => format!(
                                    "{kind} 0x{:04X} inst {} eg {}",
                                    entry.service, entry.instance, group
                                ),
                                None => format!(
                                    "{kind} 0x{:04X} inst {} ttl {}",
                                    entry.service, entry.instance, entry.ttl
                                ),
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .unwrap_or_default();
            SomeIpRow {
                t_us: event.t_us,
                bus: event.bus,
                dir: if event.tx { "Tx" } else { "Rx" },
                service: event.service,
                method: event.method,
                kind: event.message_type,
                src: format!("{}:{}", event.src, event.src_port),
                dst: format!("{}:{}", event.dst, event.dst_port),
                fields: fields.join(" "),
                sd,
            }
        })
        .collect()
}

pub fn someip_kind_label(kind: u8) -> &'static str {
    match kind {
        0x00 => "Request",
        0x01 => "RequestNoReturn",
        0x02 => "Notification",
        0x80 => "Response",
        0x81 => "Error",
        _ => "Other",
    }
}

// ---------------------------------------------------------------------------
// Live series (Rate / Graphic / State styles)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct RatePoint {
    pub total: f64,
    pub bus_rates: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct ChartSeries {
    pub key: SigKey,
    pub name: String,
    pub bus: String,
    pub path: String,
    pub unit: String,
    pub color: usize,
    pub plot: bool,
    pub points: Vec<(u64, f64)>,
    pub latest: Option<(u64, f64)>,
    pub observed: Option<(f64, f64)>,
    pub declared: Option<(f64, f64)>,
    /// True when `points`, cursor values and stats came from an exact
    /// full-resolution window query (false = no exact data for this window).
    pub exact: bool,
    /// Exact cursor readouts aligned with the panel's cursor list order.
    pub exact_cursor_values: Vec<Option<f64>>,
    /// Exact A/B statistics over the requested cursor range.
    pub exact_stats: Option<crate::exact::ExactStats>,
}

pub fn chart_observed_range(app: &App, key: &SigKey) -> Option<(f64, f64)> {
    let sub = signal_sub(app, key)?;
    (sub.min.is_finite() && sub.max.is_finite()).then_some((sub.min, sub.max))
}

pub fn chart_data_bounds(app: &App, window: usize) -> Option<(u64, u64)> {
    let cfg = app.graphics.get(window)?;
    let mut first: Option<u64> = None;
    let mut last: Option<u64> = None;
    for signal in &cfg.signals {
        let Some(sub) = signal_sub(app, &signal.key) else {
            continue;
        };
        if let Some(t) = sub.recent.first_t() {
            first = Some(first.map_or(t, |cur| cur.min(t)));
        }
        if let Some(t) = sub.recent.last_t() {
            last = Some(last.map_or(t, |cur| cur.max(t)));
        }
    }
    first.zip(last)
}

pub fn chart_series(app: &App, window: usize) -> Vec<ChartSeries> {
    let Some(cfg) = app.graphics.get(window) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (color, signal) in cfg.signals.iter().enumerate() {
        let sub = signal_sub(app, &signal.key);
        // Curves are filled only by the exact window query; there is no
        // sampled-history fallback rendered in Graphic.
        let points = Vec::new();
        let latest = sub.and_then(|sub| sub.recent.last_t().map(|t| (t, sub.latest)));
        out.push(ChartSeries {
            key: signal.key.clone(),
            name: signal.key.name().to_string(),
            bus: signal_bus(app, &signal.key),
            path: signal_path(app, &signal.key).unwrap_or_default(),
            unit: sub.map(|sub| sub.unit.clone()).unwrap_or_default(),
            color,
            plot: signal.plot,
            points,
            latest,
            observed: chart_observed_range(app, &signal.key),
            declared: app.declared_range(&signal.key),
            exact: false,
            exact_cursor_values: Vec::new(),
            exact_stats: None,
        });
    }
    out
}

pub fn signal_display_meta(app: &App, key: &SigKey) -> (String, String, String, String) {
    (
        key.name().to_string(),
        signal_bus(app, key),
        signal_path(app, key).unwrap_or_default(),
        signal_sub(app, key)
            .map(|sub| sub.unit.clone())
            .unwrap_or_default(),
    )
}

// ---------------------------------------------------------------------------
// Buses window projection / hardware probe
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct BusDescriptionView {
    pub kind: &'static str,
    pub path: String,
    pub cluster: String,
}

impl BusDescriptionView {
    pub fn file_name(&self) -> String {
        std::path::Path::new(&self.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.clone())
    }
}

#[derive(Clone, Debug)]
pub struct BusNodeView {
    pub name: String,
    pub simulated: bool,
    pub entries: usize,
}

#[derive(Clone, Debug)]
pub struct BusHwAttachmentView {
    pub driver: String,
    pub adapter: i32,
    pub kbps: u32,
    pub fd: bool,
    pub can_tx: bool,
    pub tx_fail: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CanBusView {
    pub bitrate_kbps: u32,
    pub fd_data_kbps: u32,
    pub nodes: Vec<BusNodeView>,
    pub attached: Option<BusHwAttachmentView>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FrTxSlotChoice {
    pub slot: u16,
    pub name: String,
    pub node: String,
}

#[derive(Clone, Debug)]
pub struct FrEcuView {
    pub name: String,
    /// Frames the description binds to this ECU as transmitter, in document
    /// order. Empty when the description lists the ECU without output ports.
    pub frames: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct FrBusView {
    pub cluster: String,
    pub attached: bool,
    pub channel: i32,
    pub cycle_us: u64,
    pub tx_slots: Vec<FrTxSlotChoice>,
    /// ECUs declared by the bound FIBEX/ARXML description. Read-only: scripts
    /// do not bind FlexRay ECUs to simulation roles the way CAN DBC nodes do.
    pub ecus: Vec<FrEcuView>,
}

#[derive(Clone, Debug)]
pub struct EthBusView {
    pub clusters: usize,
    pub pdus: usize,
    pub endpoints: usize,
    pub attached: Option<String>,
}

#[derive(Clone, Debug)]
pub struct BusView {
    pub kind: &'static str,
    pub index: u8,
    pub label: String,
    pub name: String,
    pub frames: usize,
    pub descriptions: Vec<BusDescriptionView>,
    pub can: Option<CanBusView>,
    pub flexray: Option<FrBusView>,
    pub ethernet: Option<EthBusView>,
}

impl BusView {
    pub fn attached(&self) -> bool {
        self.can.as_ref().is_some_and(|can| can.attached.is_some())
            || self.flexray.as_ref().is_some_and(|fr| fr.attached)
            || self
                .ethernet
                .as_ref()
                .is_some_and(|eth| eth.attached.is_some())
    }
}

fn describe_source(source: &crate::model::ClusterSource) -> BusDescriptionView {
    match source {
        crate::model::ClusterSource::Arxml { path, cluster } => BusDescriptionView {
            kind: "arxml",
            path: path.clone(),
            cluster: cluster.clone(),
        },
        crate::model::ClusterSource::Fibex { path } => BusDescriptionView {
            kind: "fibex",
            path: path.clone(),
            cluster: String::new(),
        },
        crate::model::ClusterSource::Dbc { path } => BusDescriptionView {
            kind: "dbc",
            path: path.clone(),
            cluster: String::new(),
        },
        crate::model::ClusterSource::Manual => BusDescriptionView {
            kind: "manual",
            path: String::new(),
            cluster: String::new(),
        },
    }
}

pub fn bus_views(app: &App) -> Vec<BusView> {
    let snap = &app.snap;
    let mut tx_node_counts: std::collections::HashMap<(u8, &str), usize> =
        std::collections::HashMap::new();
    for entry in &snap.tx {
        *tx_node_counts
            .entry((entry.channel, entry.node.as_str()))
            .or_default() += 1;
    }
    let mut buses: Vec<BusView> = snap
        .channels
        .iter()
        .enumerate()
        .map(|(index, channel)| {
            let mut descriptions: Vec<BusDescriptionView> = channel
                .dbc_paths
                .iter()
                .filter(|path| !path.trim().is_empty())
                .map(|path| BusDescriptionView {
                    kind: "dbc",
                    path: path.clone(),
                    cluster: String::new(),
                })
                .collect();
            descriptions.extend(app.can_arxml.get(&(index as u8)).into_iter().flatten().map(
                |(path, cluster)| BusDescriptionView {
                    kind: "arxml",
                    path: path.clone(),
                    cluster: cluster.clone(),
                },
            ));
            let model_frames = snap
                .model_frames
                .keys()
                .filter(|(ch, _, _)| usize::from(*ch) == index)
                .count();
            let frames = if model_frames > 0 {
                model_frames
            } else {
                channel.dbc.as_ref().map_or(0, |db| db.order.len())
            };
            let nodes = channel
                .dbc
                .as_ref()
                .map(|db| {
                    db.nodes
                        .iter()
                        .map(|node| BusNodeView {
                            name: node.clone(),
                            simulated: channel.role_of(node) == crate::app::NodeRole::Simulated,
                            entries: tx_node_counts
                                .get(&(index as u8, node.as_str()))
                                .copied()
                                .unwrap_or(0),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let attached =
                snap.hw
                    .iter()
                    .find(|hw| hw.bus == index as u8)
                    .map(|hw| BusHwAttachmentView {
                        driver: hw.driver.word().to_string(),
                        adapter: hw.adapter,
                        kbps: hw.kbps,
                        fd: hw.fd,
                        can_tx: hw.can_tx,
                        tx_fail: hw
                            .tx_fail
                            .as_ref()
                            .map(|(reason, count)| format!("{reason} ×{count}")),
                    });
            BusView {
                kind: "can",
                index: index as u8,
                label: format!("CAN{}", index + 1),
                name: channel.name.clone(),
                frames,
                descriptions,
                can: Some(CanBusView {
                    bitrate_kbps: channel.bitrate_kbps,
                    fd_data_kbps: channel.fd_data_kbps,
                    nodes,
                    attached,
                }),
                flexray: None,
                ethernet: None,
            }
        })
        .collect();
    for bus in app.fr_buses.keys() {
        let watch = snap.fr_watches.iter().find(|watch| watch.bus == *bus);
        let fr_comm = app.fr_comm(*bus);
        let model = fr_comm.and_then(|comm| comm.clusters.values().next());
        let descriptions: Vec<BusDescriptionView> = app
            .fr_sources
            .get(bus)
            .into_iter()
            .flatten()
            .map(describe_source)
            .collect();
        let frames = fr_comm
            .zip(model)
            .map(|(comm, cluster)| comm.frames_in_cluster(cluster.id).count())
            .filter(|count| *count > 0)
            .unwrap_or_else(|| app.fr_db(*bus).map_or(0, |db| db.frames.len()));
        let fr_db = app.fr_db(*bus);
        let cycle_us = fr_db
            .as_ref()
            .map(|db| (db.params.cycle_time_ms * 1_000.0).round() as u64)
            .unwrap_or(0);
        let tx_slots = fr_db
            .as_ref()
            .map(|db| {
                let mut slots = std::collections::BTreeMap::new();
                for (index, frame) in db.frames.iter().enumerate() {
                    let Some(node) = db.frame_sender(index) else {
                        continue;
                    };
                    if frame.triggering.slot_id > u32::from(u16::MAX) {
                        continue;
                    }
                    slots
                        .entry(frame.triggering.slot_id as u16)
                        .or_insert_with(|| FrTxSlotChoice {
                            slot: frame.triggering.slot_id as u16,
                            name: frame.name.clone(),
                            node: node.to_string(),
                        });
                }
                slots.into_values().collect()
            })
            .unwrap_or_default();
        let label = app.fr_bus_name(*bus);
        buses.push(BusView {
            kind: "flexray",
            index: *bus,
            label: label.clone(),
            name: label,
            frames,
            descriptions,
            can: None,
            flexray: Some(FrBusView {
                cluster: app.fr_cluster_label(*bus),
                attached: watch.is_some(),
                channel: watch.map(|watch| watch.channel_index).unwrap_or(-1),
                cycle_us,
                tx_slots,
                ecus: fr_db
                    .map(|db| {
                        db.ecus
                            .iter()
                            .map(|name| FrEcuView {
                                name: name.clone(),
                                frames: db
                                    .frames
                                    .iter()
                                    .enumerate()
                                    .filter(|(index, _)| {
                                        db.frame_sender(*index) == Some(name.as_str())
                                    })
                                    .map(|(_, frame)| frame.name.clone())
                                    .collect(),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            ethernet: None,
        });
    }
    for bus in app.eth_buses.keys() {
        let descriptions: Vec<BusDescriptionView> = app
            .eth_sources
            .get(bus)
            .into_iter()
            .flatten()
            .map(describe_source)
            .collect();
        let eth_comm = app.eth_comm(*bus);
        let clusters = eth_comm
            .map(|comm| comm.clusters.len())
            .unwrap_or_else(|| app.eth_buses.get(bus).map_or(0, |db| db.clusters.len()));
        let frames = eth_comm
            .map(|comm| {
                comm.frames
                    .values()
                    .filter(|frame| {
                        matches!(frame.address, crate::model::FrameAddress::Ethernet { .. })
                    })
                    .count()
            })
            .filter(|count| *count > 0)
            .unwrap_or_else(|| app.eth_buses.get(bus).map_or(0, |db| db.frames.len()));
        let eth_db = app.eth_buses.get(bus).map(|db| db.as_ref());
        let label = app.eth_bus_label(*bus);
        buses.push(BusView {
            kind: "ethernet",
            index: *bus,
            label: label.clone(),
            name: label,
            frames,
            descriptions,
            can: None,
            flexray: None,
            ethernet: Some(EthBusView {
                clusters,
                pdus: eth_db.map_or(0, |db| db.pdus.len()),
                endpoints: eth_db.map_or(0, |db| db.endpoints.len()),
                attached: snap.eth_attached.get(bus).cloned(),
            }),
        });
    }
    buses.sort_by_key(|bus| {
        let order = match bus.kind {
            "can" => 0,
            "flexray" => 1,
            _ => 2,
        };
        (order, bus.index)
    });
    buses
}

// ---------------------------------------------------------------------------
// Generator window projection
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct GenSection {
    pub kind: &'static str,
    pub index: u8,
    pub label: String,
    pub name: String,
    pub entries: usize,
    pub active: usize,
}

pub fn gen_sections(app: &App) -> Vec<GenSection> {
    let mut sections = Vec::new();
    for (index, channel) in app.snap.channels.iter().enumerate() {
        let entries: Vec<_> = app
            .snap
            .tx
            .iter()
            .filter(|entry| entry.channel == index as u8)
            .collect();
        sections.push(GenSection {
            kind: "can",
            index: index as u8,
            label: format!("CAN{}", index + 1),
            name: channel.name.clone(),
            entries: entries.len(),
            active: entries.iter().filter(|entry| entry.active).count(),
        });
    }
    for bus in app.fr_buses.keys() {
        let entries: Vec<_> = app
            .snap
            .fr_tx
            .iter()
            .filter(|entry| entry.bus == *bus)
            .collect();
        sections.push(GenSection {
            kind: "flexray",
            index: *bus,
            label: format!("FR{bus}"),
            name: app.fr_bus_name(*bus),
            entries: entries.len(),
            active: entries.iter().filter(|entry| entry.active).count(),
        });
    }
    sections.push(GenSection {
        kind: "blocks",
        index: 0,
        label: "Replay blocks".to_string(),
        name: "Replay blocks".to_string(),
        entries: app.snap.blocks.len(),
        active: app.snap.blocks.iter().filter(|block| block.enabled).count(),
    });
    sections
}

pub fn can_bus_choices(app: &App) -> Vec<(u8, String)> {
    app.snap
        .channels
        .iter()
        .enumerate()
        .map(|(index, channel)| (index as u8, channel.name.clone()))
        .collect()
}

pub fn format_replay_ids(ids: &[(u32, bool)]) -> String {
    ids.iter()
        .map(|(id, extended)| format!("0x{id:X}{}", if *extended { "x" } else { "" }))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn parse_replay_ids(text: &str) -> Result<Vec<(u32, bool)>, String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for token in text
        .split(|ch: char| ch.is_whitespace() || ch == ',')
        .filter(|token| !token.is_empty())
    {
        let extended_suffix = token.ends_with('x') || token.ends_with('X');
        let raw = if extended_suffix {
            &token[..token.len() - 1]
        } else {
            token
        };
        let hex = raw
            .strip_prefix("0x")
            .or_else(|| raw.strip_prefix("0X"))
            .unwrap_or(raw);
        if hex.is_empty() || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(format!("invalid id \"{token}\" (use 100 or 3F4x)"));
        }
        let value = u32::from_str_radix(hex, 16)
            .map_err(|_| format!("id {token} is outside 0..0x1FFFFFFF"))?;
        if value > 0x1fff_ffff {
            return Err(format!("id {token} is outside 0..0x1FFFFFFF"));
        }
        let extended = extended_suffix || value > 0x7ff;
        if seen.insert((value, extended)) {
            out.push((value, extended));
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct HwChannelView {
    pub driver: String,
    pub index: i32,
    pub name: String,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct EthChannelView {
    pub device: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct HardwareView {
    pub can: Vec<HwChannelView>,
    pub fr: Vec<HwChannelView>,
    pub eth: Vec<EthChannelView>,
    pub can_error: String,
    pub fr_error: String,
    pub eth_error: String,
}

/// Probes the hardware drivers in isolated helper processes on Windows so a
/// crashing vendor DLL cannot take the UI down with it. The child runs the
/// hidden `--internal-hw-probe=<vendor>` mode in `main.rs` and prints one
/// `HardwareView` JSON object. Any crash, hang or malformed answer becomes an
/// inline error for that driver only; the other drivers still populate.
#[cfg(all(windows, not(test)))]
pub fn probe_hardware() -> HardwareView {
    let [kvaser, vector, eth] = std::thread::scope(|scope| {
        let kvaser = scope.spawn(|| isolated_probe("kvaser"));
        let vector = scope.spawn(|| isolated_probe("vector"));
        let eth = scope.spawn(|| isolated_probe("eth"));
        [
            kvaser
                .join()
                .unwrap_or_else(|_| failed_probe("kvaser", "probe worker panicked")),
            vector
                .join()
                .unwrap_or_else(|_| failed_probe("vector", "probe worker panicked")),
            eth.join()
                .unwrap_or_else(|_| failed_probe("eth", "probe worker panicked")),
        ]
    });
    merge_probe_results(kvaser, vector, eth)
}

/// Direct probe for tests and non-Windows builds (and the helper process).
#[cfg(any(not(windows), test))]
pub fn probe_hardware() -> HardwareView {
    probe_hardware_target("all")
}

/// One helper-process probe. `target` is `kvaser`, `vector`, `eth` or `all`.
pub fn probe_hardware_target(target: &str) -> HardwareView {
    match target {
        "kvaser" => probe_kvaser(),
        "vector" => probe_vector(),
        "eth" => probe_eth(),
        _ => merge_probe_results(probe_kvaser(), probe_vector(), probe_eth()),
    }
}

fn probe_kvaser() -> HardwareView {
    let mut view = HardwareView::default();
    match crate::hw::kvaser::enumerate() {
        Ok(list) => {
            view.can = list
                .into_iter()
                .map(|channel| HwChannelView {
                    driver: "Kvaser".to_string(),
                    index: channel.index,
                    name: channel.name,
                    detail: None,
                })
                .collect();
        }
        Err(error) => view.can_error = format!("Kvaser: {error}"),
    }
    view
}

fn probe_vector() -> HardwareView {
    let mut view = HardwareView::default();
    match crate::hw::vector::enumerate() {
        Ok(list) => {
            let mut fr_counts = std::collections::BTreeMap::new();
            for channel in &list {
                *fr_counts.entry(channel.name.clone()).or_insert(0u32) += 1;
            }
            view.fr = list
                .iter()
                .filter(|channel| channel.flexray)
                .map(|channel| HwChannelView {
                    driver: "Vector".to_string(),
                    index: channel.index,
                    name: channel.name.clone(),
                    detail: (fr_counts.get(&channel.name).copied().unwrap_or(0) > 1)
                        .then(|| format!("dev {}", channel.hw_index)),
                })
                .collect();
            let list: Vec<_> = list
                .into_iter()
                .filter(|channel| !(channel.flexray && !channel.can))
                .collect();
            let mut counts = std::collections::BTreeMap::new();
            for channel in &list {
                *counts.entry(channel.name.clone()).or_insert(0u32) += 1;
            }
            view.can = list
                .into_iter()
                .map(|channel| {
                    let detail = (counts.get(&channel.name).copied().unwrap_or(0) > 1).then(|| {
                        if channel.serial_number != 0 {
                            format!("S/N {}", channel.serial_number)
                        } else {
                            format!("dev {}", channel.hw_index)
                        }
                    });
                    HwChannelView {
                        driver: "Vector".to_string(),
                        index: channel.index,
                        name: channel.name,
                        detail,
                    }
                })
                .collect();
        }
        Err(error) => {
            let message = format!("Vector: {error}");
            view.can_error = message.clone();
            view.fr_error = message;
        }
    }
    view
}

fn probe_eth() -> HardwareView {
    let mut view = HardwareView::default();
    match crate::hw::Hardware::eth_interfaces() {
        Ok(list) => {
            view.eth = list
                .into_iter()
                .map(|iface| EthChannelView {
                    name: if iface.description.is_empty() {
                        iface.device.clone()
                    } else {
                        format!("{} · {}", iface.device, iface.description)
                    },
                    device: iface.device,
                })
                .collect();
        }
        Err(error) => view.eth_error = error,
    }
    view
}

fn merge_probe_results(
    kvaser: HardwareView,
    vector: HardwareView,
    eth: HardwareView,
) -> HardwareView {
    let mut can = kvaser.can;
    can.extend(vector.can);
    let can_empty = can.is_empty();
    let can_errors: Vec<String> = [kvaser.can_error, vector.can_error]
        .into_iter()
        .filter(|error| !error.is_empty())
        .collect();
    HardwareView {
        can,
        fr: vector.fr,
        eth: eth.eth,
        can_error: if can_empty {
            can_errors.join("；")
        } else {
            String::new()
        },
        fr_error: vector.fr_error,
        eth_error: eth.eth_error,
    }
}

#[cfg(all(windows, not(test)))]
fn failed_probe(target: &str, detail: &str) -> HardwareView {
    let label = match target {
        "kvaser" => "Kvaser",
        "vector" => "Vector",
        _ => "Ethernet",
    };
    let message = format!("{label}: {detail}");
    match target {
        "kvaser" => HardwareView {
            can_error: message,
            ..Default::default()
        },
        "vector" => HardwareView {
            can_error: message.clone(),
            fr_error: message,
            ..Default::default()
        },
        _ => HardwareView {
            eth_error: message,
            ..Default::default()
        },
    }
}

#[cfg(all(windows, not(test)))]
fn isolated_probe(target: &str) -> HardwareView {
    match run_probe_child(target) {
        Ok(view) => view,
        Err(error) => failed_probe(target, &error),
    }
}

#[cfg(all(windows, not(test)))]
fn run_probe_child(target: &str) -> Result<HardwareView, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let exe = std::env::current_exe()
        .map_err(|error| format!("cannot locate roxy-can executable: {error}"))?;
    let mut command = Command::new(exe);
    command
        .arg(format!("--internal-hw-probe={target}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start probe process: {error}"))?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() > Duration::from_secs(5) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("probe process timed out (driver hung)".to_string());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                let _ = child.kill();
                return Err(format!("probe wait failed: {error}"));
            }
        }
    };
    let mut text = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut text);
    }
    if !status.success() {
        let code = status
            .code()
            .map(|code| format!("{:#010X}", code as u32))
            .unwrap_or_else(|| "unknown".to_string());
        return Err(format!("probe process crashed (exit code {code})"));
    }
    serde_json::from_str(&text).map_err(|error| format!("probe returned invalid output: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::bus::BusCommand;

    fn live_sample_app() -> App {
        let mut app = App::headless();
        for ch in 0..app.snap.channel_count {
            let nodes: Vec<String> = app
                .snap
                .channels
                .get(ch)
                .and_then(|c| c.dbc.as_ref())
                .map(|db| db.nodes.clone())
                .unwrap_or_default();
            for node in nodes {
                app.set_node_role(ch as u8, &node, crate::app::NodeRole::Simulated);
            }
        }
        for entry in &app.snap.tx.clone() {
            app.send(BusCommand::SetEntryActive {
                ch: entry.channel,
                id: entry.id,
                on: true,
            });
        }
        app.start_virtual();
        app.advance_clock(20_000);
        app.tick(20_000);
        app
    }

    #[test]
    fn flexray_bus_views_list_the_declared_ecus() {
        let mut app = App::headless();
        app.add_fr_description(
            0,
            crate::channel::description_source(
                crate::test_assets::path("FlexRaySample.arxml"),
                None,
            ),
        )
        .expect("description binds");
        let expected = app.fr_db(0).expect("description loaded").ecus.clone();
        assert!(!expected.is_empty(), "the fixture declares ECUs");
        let view = bus_views(&app)
            .into_iter()
            .find(|bus| bus.kind == "flexray" && bus.index == 0)
            .expect("FlexRay bus view");
        let ecus = view.flexray.expect("FlexRay detail").ecus;
        assert_eq!(
            ecus.iter().map(|ecu| ecu.name.as_str()).collect::<Vec<_>>(),
            expected,
            "Buses shows every ECU declared by the description"
        );
    }

    #[test]
    fn flexray_bus_views_map_fibex_output_ports_to_frames() {
        let source = std::fs::read(crate::test_assets::path("FlexRayFibexA.xml"))
            .expect("synthetic FIBEX exists");
        let mut text = crate::dbc::text_from_bytes(source);
        let ecu = r#"<fx:ECUS><fx:ECU ID="E1"><ho:SHORT-NAME>SenderEcu</ho:SHORT-NAME>
<fx:CONNECTORS><fx:CONNECTOR ID="C1"><fx:OUTPUTS>
<fx:OUTPUT-PORT ID="OP1"><fx:FRAME-TRIGGERING-REF ID-REF="FT0"/></fx:OUTPUT-PORT>
</fx:OUTPUTS></fx:CONNECTOR></fx:CONNECTORS></fx:ECU></fx:ECUS>"#;
        let at = text
            .rfind("</fx:ELEMENTS>")
            .expect("FIBEX ELEMENTS closing tag");
        text.insert_str(at, ecu);
        let path =
            std::env::temp_dir().join(format!("roxy_fibex_sender_{}.xml", std::process::id()));
        std::fs::write(&path, text).expect("write temp FIBEX");
        let path = path.to_string_lossy().into_owned();
        let mut app = App::headless();
        app.add_fr_description(0, crate::channel::description_source(&path, None))
            .expect("modified FIBEX binds");
        let db = app.fr_db(0).expect("description loaded");
        let expected_frames: Vec<String> = db
            .frames
            .iter()
            .enumerate()
            .filter(|(index, _)| db.frame_sender(*index) == Some("SenderEcu"))
            .map(|(_, frame)| frame.name.clone())
            .collect();
        assert!(!expected_frames.is_empty(), "the output port binds a frame");
        let view = bus_views(&app)
            .into_iter()
            .find(|bus| bus.kind == "flexray" && bus.index == 0)
            .expect("FlexRay bus view");
        let ecus = view.flexray.expect("FlexRay detail").ecus;
        let sender = ecus
            .iter()
            .find(|ecu| ecu.name == "SenderEcu")
            .expect("declared ECU is listed");
        assert_eq!(sender.frames, expected_frames);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn probe_results_merge_driver_errors_without_hiding_channels() {
        let kvaser = HardwareView {
            can_error: "Kvaser: driver missing".to_string(),
            ..Default::default()
        };
        let vector = HardwareView {
            can: vec![HwChannelView {
                driver: "Vector".to_string(),
                index: 0,
                name: "VN1610 Channel 1".to_string(),
                detail: None,
            }],
            fr_error: "Vector: flexray unavailable".to_string(),
            ..Default::default()
        };
        let eth = HardwareView {
            eth_error: "Npcap missing".to_string(),
            ..Default::default()
        };
        let merged = merge_probe_results(kvaser, vector, eth);
        assert_eq!(merged.can.len(), 1);
        assert!(
            merged.can_error.is_empty(),
            "one working CAN driver hides the other driver's missing error"
        );
        assert_eq!(merged.fr_error, "Vector: flexray unavailable");
        assert_eq!(merged.eth_error, "Npcap missing");

        let neither = merge_probe_results(
            HardwareView {
                can_error: "Kvaser: driver missing".to_string(),
                ..Default::default()
            },
            HardwareView {
                can_error: "Vector: driver missing".to_string(),
                ..Default::default()
            },
            HardwareView::default(),
        );
        assert!(neither.can.is_empty());
        assert!(neither.can_error.contains("Kvaser"));
        assert!(neither.can_error.contains("Vector"));
    }

    #[test]
    fn probe_views_round_trip_through_child_json() {
        let view = HardwareView {
            can: vec![HwChannelView {
                driver: "Kvaser".to_string(),
                index: 2,
                name: "Leaf".to_string(),
                detail: Some("dev 1".to_string()),
            }],
            fr: Vec::new(),
            eth: vec![EthChannelView {
                device: "\\Device\\NPF_{x}".to_string(),
                name: "Ethernet".to_string(),
            }],
            can_error: String::new(),
            fr_error: String::new(),
            eth_error: String::new(),
        };
        let json = serde_json::to_string(&view).expect("serialize probe view");
        let back: HardwareView = serde_json::from_str(&json).expect("parse probe view");
        assert_eq!(back.can.len(), 1);
        assert_eq!(back.can[0].name, "Leaf");
        assert_eq!(back.eth[0].device, "\\Device\\NPF_{x}");
    }

    #[test]
    fn write_filters_hex_ids_and_csv_escape() {
        let rows = vec![
            WriteRow {
                wall_us: 3_661_234,
                kind: "warn",
                text: "bad frame 0x100 from node".to_string(),
            },
            WriteRow {
                wall_us: 3_662_000,
                kind: "error",
                text: "handler failed, \"quoted\" 0x3F4".to_string(),
            },
            WriteRow {
                wall_us: 3_663_000,
                kind: "script",
                text: "debug output".to_string(),
            },
        ];
        assert!(write_row_matches(&rows[0], ""));
        assert!(write_row_matches(&rows[0], "kind:warn 0x100"));
        assert!(write_row_matches(&rows[0], "warning"));
        assert!(!write_row_matches(&rows[0], "error"));
        assert!(write_row_matches(&rows[1], "kind:error,script -debug"));
        assert!(write_row_matches(&rows[2], "-kind:warn -0x100"));
        assert_eq!(
            write_hex_ids("reload 0x100, 0X3f4 and 0x100 then 0x1ABCDEF"),
            vec![0x100, 0x3F4, 0x1AB_CDEF]
        );
        assert!(write_hex_ids("no address here").is_empty());
        let csv = write_log_csv(&rows);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "wall_time,kind,text");
        assert_eq!(lines[1], "00:00:03.661,warn,bad frame 0x100 from node");
        assert_eq!(
            lines[2],
            "00:00:03.662,error,\"handler failed, \"\"quoted\"\" 0x3F4\""
        );
    }

    #[test]
    fn write_lines_wrap_with_timestamp_prefix_and_continuation_indent() {
        let wrapped = write_wrapped_lines(
            3_661_234,
            "bad frame 0x100 from node and a longer trailing marker",
            36,
        );
        assert!(wrapped.len() > 1, "{wrapped:?}");
        for line in &wrapped {
            assert!(canvat::text_width(line) <= 36, "too wide: {line:?}");
        }
        assert!(wrapped[0].starts_with(" 00:00:03.661  bad"));
        for line in &wrapped[1..] {
            assert!(line.starts_with("               "), "aligned: {line:?}");
        }
        let joined: String = wrapped
            .iter()
            .map(|line| {
                line.strip_prefix("               ")
                    .unwrap_or(line)
                    .trim_start()
            })
            .collect();
        let compact: String = joined.chars().filter(|ch| !ch.is_whitespace()).collect();
        assert!(compact.contains("trailingmarker"), "{wrapped:?}");
        assert_eq!(
            write_wrapped_lines(3_661_234, "", 80),
            vec![" 00:00:03.661"]
        );
        let narrow = write_wrapped_lines(0, "abcdefgh", 4);
        assert!(!narrow.is_empty());
        for line in &narrow {
            assert!(canvat::text_width(line) <= 4, "too wide: {line:?}");
        }
        let narrow_joined: String = narrow.iter().map(|line| line.trim()).collect();
        assert!(narrow_joined.contains("abcdefgh"), "{narrow:?}");
    }

    #[test]
    fn trace_rows_merge_and_filter() {
        let app = live_sample_app();
        let rows = build_trace_rows(&app, "", 1000);
        assert!(!rows.is_empty(), "the sample generators produce frames");
        let row = &rows[0];
        assert!(trace_matches(row, &format!("id:0x{:X}", row.id)));
        assert!(!trace_matches(row, "name:definitely_missing_name"));
        assert!(trace_matches(row, &format!("bus:{}", row.bus)));
    }

    #[test]
    fn catalog_lists_sample_signals_and_adds_values() {
        let mut app = App::headless();
        let catalog = build_catalog(&app);
        assert!(
            catalog
                .channels
                .iter()
                .any(|channel| channel.kind == "can" && !channel.messages.is_empty()),
            "sample DBC messages are in the picker catalog"
        );
        app.new_values_window();
        let key = catalog.channels[0].messages[0].signals[0].key.clone();
        app.set_win_signal(crate::workspace::PopupTarget::Values(0), key, true);
        app.settle();
        let view = values_view(&app, 0, "");
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].value_text, "-");
        assert_eq!(view.rows[0].bus, "CAN1");
    }

    #[test]
    fn value_cards_keep_configured_decimals_for_integer_values() {
        assert_eq!(value_text_for(None, 42.0, 1), "42.0");
        assert_eq!(value_text_for(None, 42.0, 2), "42.00");
        assert_eq!(value_text_for(None, 42.0, 0), "42");
        assert_eq!(value_text_for(None, 42.26, 1), "42.3");
        assert_eq!(value_text_for(Some("OFF"), 0.0, 2), "OFF");
    }

    #[test]
    fn state_and_stats_project_live_data() {
        let app = live_sample_app();
        let stats = stats_rows(&app);
        assert!(!stats.is_empty());
        let bus = bus_stats(&app);
        assert_eq!(bus.len(), 2);
        let rows = write_rows(&app);
        assert!(rows.is_empty() || !rows[0].text.is_empty());
        let _ = canvat::Buffer::new(1, 1);
    }

    #[test]
    fn replay_ids_format_parse_and_reject_bad_tokens() {
        let ids = vec![(0x100, false), (0x3F4, true), (0x1ABCDEF, true)];
        let text = format_replay_ids(&ids);
        assert_eq!(text, "0x100, 0x3F4x, 0x1ABCDEFx");
        assert_eq!(parse_replay_ids(&text).expect("round trip"), ids);
        assert_eq!(
            parse_replay_ids("0x100 0x100, 3f4x, 800").expect("deduped mixed forms"),
            vec![(0x100, false), (0x3F4, true), (0x800, true)]
        );
        assert_eq!(parse_replay_ids("").expect("empty means all"), Vec::new());
        assert!(
            parse_replay_ids("zz")
                .expect_err("garbage")
                .contains("invalid id")
        );
        assert!(
            parse_replay_ids("20000000")
                .expect_err("out of range")
                .contains("outside")
        );
    }

    #[test]
    fn catalog_and_generator_sections_track_entries_and_ranges() {
        let mut app = App::headless();
        let catalog = build_catalog(&app);
        let channel = catalog
            .channels
            .iter()
            .find(|channel| channel.kind == "can" && !channel.messages.is_empty())
            .expect("CAN catalog");
        let message = &channel.messages[0];
        assert!(message.id > 0);
        let signal = &message.signals[0];
        assert!(signal.min <= signal.max, "DBC range reaches the catalog");
        let before = gen_sections(&app);
        let can_entries = before
            .iter()
            .find(|section| section.kind == "can" && section.index == channel.index)
            .expect("CAN section")
            .entries;
        app.add_tx(channel.index, 0x7A0);
        let after = gen_sections(&app);
        assert_eq!(
            after
                .iter()
                .find(|section| section.kind == "can" && section.index == channel.index)
                .expect("CAN section")
                .entries,
            can_entries + 1
        );
        let blocks_before = after
            .iter()
            .find(|section| section.kind == "blocks")
            .expect("blocks section")
            .entries;
        app.add_replay_block(0, "Demo".into(), "x.asc".into(), None, None);
        let final_sections = gen_sections(&app);
        assert_eq!(
            final_sections
                .iter()
                .find(|section| section.kind == "blocks")
                .expect("blocks section")
                .entries,
            blocks_before + 1
        );
    }
}
