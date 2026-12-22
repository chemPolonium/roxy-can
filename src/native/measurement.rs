//! Measurement Setup window: recorders, page/filter assignments and shared
//! named filters/input filters.

use canvat::{
    Key, KeyEvent, Line, MouseButton, MouseEvent, MouseKind, Rect, ScrollState, Style, TableState,
    TextInputOptions, TextInputState, View, text_width,
};

use super::app::{Hit, MenuAction, Modal, NativeApp, PanelKey, PanelRef, Ui};
use super::theme::{Palette, Role, role_style, st};
use crate::app::App as Session;
use crate::bus::BusCommand;

pub(super) const FILTER_FORMAT_KEY: &str = "nativeMeasurement";

fn parse_id_filter(text: &str) -> Vec<(u32, bool)> {
    text.split([',', ' ', ';'])
        .filter(|part| !part.is_empty())
        .map(|raw| {
            let token = raw.trim();
            match token.strip_suffix(['x', 'X']) {
                Some(hex) => (u32::from_str_radix(hex, 16).unwrap_or(0), true),
                None => (u32::from_str_radix(token, 16).unwrap_or(0), false),
            }
        })
        .filter(|&(id, _)| id != 0)
        .collect()
}

fn parse_record_filter(text: &str) -> crate::recorder::RecordFilter {
    let mut filter = crate::recorder::RecordFilter::default();
    for raw in text.split([',', ' ', ';']) {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        match token
            .strip_prefix(['f', 'F'])
            .and_then(|rest| rest.strip_prefix(['r', 'R']))
        {
            Some(rest) => {
                let Some((bus, slot)) = rest.split_once(':') else {
                    continue;
                };
                if let (Ok(bus), Ok(slot)) = (bus.trim().parse::<u8>(), slot.trim().parse::<u16>())
                {
                    filter.fr.push((bus, slot));
                }
            }
            None => {
                if let Some(rest) = token
                    .strip_prefix("CAN")
                    .or_else(|| token.strip_prefix("can"))
                {
                    let Some((bus, id)) = rest.split_once(':') else {
                        continue;
                    };
                    let Ok(bus) = bus.trim().parse::<u8>() else {
                        continue;
                    };
                    for (id, ext) in parse_id_filter(id) {
                        filter.can.push((Some(bus.saturating_sub(1)), id, ext));
                    }
                } else {
                    for (id, ext) in parse_id_filter(token) {
                        filter.can.push((None, id, ext));
                    }
                }
            }
        }
    }
    filter
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, Default)]
pub(super) struct NativeFilter {
    pub id: String,
    pub name: String,
    pub text: String,
    pub enabled: bool,
}

/// One parsed token of a measurement input filter: `CAN1:100x`, `FR0:13` or
/// a bare CAN id (`100`, `3F4x`). Empty text means "match everything".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FilterToken {
    Can {
        channel: Option<u8>,
        id: u32,
        ext: bool,
    },
    Fr {
        bus: u8,
        slot: u16,
    },
}

/// A panel row/signal address tested against an input filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FilterTarget {
    Can { ch: u8, id: u32, ext: bool },
    Fr { bus: u8, slot: u16 },
}

#[derive(Clone, Debug, Default)]
pub(super) struct MeasurementFilter {
    tokens: Vec<FilterToken>,
}

fn parse_filter_id(text: &str) -> Option<(u32, bool)> {
    let (body, ext) = match text.strip_suffix('x').or_else(|| text.strip_suffix('X')) {
        Some(body) => (body, true),
        None => (text, false),
    };
    if body.is_empty() || !body.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    let id = u32::from_str_radix(body, 16).ok()?;
    (id > 0).then_some((id, ext))
}

pub(super) fn parse_measurement_filter(text: &str) -> Vec<FilterToken> {
    let mut tokens = Vec::new();
    for raw in text.split([',', ';', ' ', '\t', '\n', '\r']) {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("fr") {
            if let Some((bus, slot)) = rest.split_once(':')
                && let (Ok(bus), Ok(slot)) = (bus.parse::<u8>(), slot.parse::<u16>())
            {
                tokens.push(FilterToken::Fr { bus, slot });
            }
            continue;
        }
        if let Some(rest) = lower.strip_prefix("can") {
            if let Some((channel, id)) = rest.split_once(':')
                && let (Ok(channel), Some((id, ext))) = (channel.parse::<u8>(), parse_filter_id(id))
            {
                tokens.push(FilterToken::Can {
                    channel: Some(channel.saturating_sub(1)),
                    id,
                    ext,
                });
            }
            continue;
        }
        if let Some((id, ext)) = parse_filter_id(&lower) {
            tokens.push(FilterToken::Can {
                channel: None,
                id,
                ext,
            });
        }
    }
    tokens
}

impl MeasurementFilter {
    pub(super) fn parse(text: &str) -> Self {
        Self {
            tokens: parse_measurement_filter(text),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    pub(super) fn matches(&self, target: Option<FilterTarget>) -> bool {
        if self.tokens.is_empty() {
            return true;
        }
        let Some(target) = target else {
            return false;
        };
        self.tokens.iter().any(|token| match (*token, target) {
            (
                FilterToken::Can { channel, id, ext },
                FilterTarget::Can {
                    ch,
                    id: target_id,
                    ext: target_ext,
                },
            ) => {
                id == target_id && ext == target_ext && channel.is_none_or(|channel| channel == ch)
            }
            (FilterToken::Fr { bus, slot }, FilterTarget::Fr { bus: b, slot: s }) => {
                bus == b && slot == s
            }
            _ => false,
        })
    }
}

/// The input filter text assigned to a visible panel, if any.
pub(super) fn window_filter_text(ui: &Ui, key: PanelKey) -> Option<&str> {
    let id = ui.window_filters.get(&key)?;
    ui.filters
        .iter()
        .find(|filter| &filter.id == id)
        .map(|filter| filter.text.as_str())
}

/// A panel is disconnected when explicitly switched off or when its assigned
/// filter module is disabled.
pub(super) fn window_is_disconnected(ui: &Ui, key: PanelKey) -> bool {
    if ui.window_disconnected.contains(&key) {
        return true;
    }
    let Some(id) = ui.window_filters.get(&key) else {
        return false;
    };
    ui.filters
        .iter()
        .find(|filter| &filter.id == id)
        .is_some_and(|filter| !filter.enabled)
}

/// Maps a signal key onto the CAN/FR target space understood by input
/// filters; Ethernet and derived channels never match a non-empty filter.
pub(super) fn signal_filter_target(
    app: &Session,
    key: &crate::observe::SigKey,
) -> Option<FilterTarget> {
    match key {
        crate::observe::SigKey::Can { id, ext, .. } => Some(FilterTarget::Can {
            ch: app.key_bus(key)?,
            id: *id,
            ext: *ext,
        }),
        crate::observe::SigKey::Fr { slot, .. } => Some(FilterTarget::Fr {
            bus: app.key_bus(key)?,
            slot: *slot,
        }),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MeasureTab {
    Recorders,
    Pages,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MeasureInput {
    RecorderName(u32),
    RecorderPath(u32),
    RecorderFilter(u32),
    FilterName(String),
    FilterText(String),
}

#[derive(Clone, Debug)]
pub(super) enum MeasureAction {
    Tab(MeasureTab),
    Close,
    StartInput(MeasureInput),
    CancelInput,
    RecorderSelect(u32),
    RecorderAdd,
    RecorderToggle(u32),
    RecorderEnable(u32, bool),
    RecorderDelete(u32),
    RecorderFilterMenu(u32),
    RecorderSetFilter(u32, String),
    SlotPrev(usize),
    SlotNext(usize),
    SlotDisconnect(usize),
    SlotFilterMenu(usize),
    SlotSetFilter(usize, String),
    FilterAdd,
    FilterToggle(String),
    FilterDelete(String),
}

pub(super) struct MeasurementModal {
    pub tab: MeasureTab,
    pub selected_recorder: Option<u32>,
    pub selected_filter: Option<String>,
    pub input: Option<(MeasureInput, TextInputState)>,
    pub error: String,
    pub list_scroll: ScrollState,
    pub filters: Vec<NativeFilter>,
}

impl MeasurementModal {
    pub(super) fn new(ui: &Ui, tab: MeasureTab) -> Self {
        let selected_recorder = ui.recorder_filters.keys().copied().min().or(None);
        Self {
            tab,
            selected_recorder,
            selected_filter: ui.filters.first().map(|filter| filter.id.clone()),
            input: None,
            error: String::new(),
            list_scroll: ScrollState::new(),
            filters: ui.filters.clone(),
        }
    }
}

pub(super) fn load_measurement_state(session: &Session, ui: &mut Ui) {
    let Some(state) = session
        .project_workspace
        .as_ref()
        .and_then(|workspace| workspace.get(FILTER_FORMAT_KEY))
    else {
        return;
    };
    if let Some(filters) = state.get("filters")
        && let Ok(filters) = serde_json::from_value::<Vec<NativeFilter>>(filters.clone())
    {
        ui.filters = filters;
    }
    if let Some(recorders) = state.get("recorderFilters").and_then(|v| v.as_object()) {
        ui.recorder_filters.clear();
        for (id, filter) in recorders {
            if let (Ok(id), Some(filter)) = (id.parse::<u32>(), filter.as_str())
                && !filter.is_empty()
            {
                ui.recorder_filters.insert(id, filter.to_string());
            }
        }
    }
    if let Some(windows) = state.get("windowFilters").and_then(|v| v.as_object()) {
        ui.window_filters.clear();
        for (key, filter) in windows {
            if let (Some(key), Some(filter)) = (parse_panel_key(key), filter.as_str())
                && !filter.is_empty()
            {
                ui.window_filters.insert(key, filter.to_string());
            }
        }
    }
    if let Some(windows) = state.get("disconnected").and_then(|v| v.as_array()) {
        ui.window_disconnected.clear();
        for key in windows.iter().filter_map(|v| v.as_str()) {
            if let Some(key) = parse_panel_key(key) {
                ui.window_disconnected.insert(key);
            }
        }
    }
}

pub(super) fn save_measurement_state(session: &mut Session, ui: &Ui) {
    let mut workspace = session
        .project_workspace
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(object) = workspace.as_object_mut() else {
        return;
    };
    let recorder_filters: serde_json::Map<String, serde_json::Value> = ui
        .recorder_filters
        .iter()
        .map(|(id, filter)| (id.to_string(), serde_json::json!(filter)))
        .collect();
    let window_filters: serde_json::Map<String, serde_json::Value> = ui
        .window_filters
        .iter()
        .map(|(key, filter)| (panel_key_text(*key), serde_json::json!(filter)))
        .collect();
    let disconnected: Vec<String> = ui
        .window_disconnected
        .iter()
        .map(|key| panel_key_text(*key))
        .collect();
    object.insert(
        FILTER_FORMAT_KEY.to_string(),
        serde_json::json!({
            "filters": ui.filters,
            "recorderFilters": recorder_filters,
            "windowFilters": window_filters,
            "disconnected": disconnected,
        }),
    );
    session.project_workspace = Some(workspace);
}

pub(super) fn panel_key_text(key: PanelKey) -> String {
    format!("{}:{}", key.kind.label(), key.id)
}

pub(super) fn parse_panel_key(text: &str) -> Option<PanelKey> {
    let (kind, id) = text.rsplit_once(':')?;
    let kind = super::app::PanelKind::ALL
        .iter()
        .copied()
        .find(|candidate| candidate.label() == kind)?;
    let id = id.parse().ok()?;
    Some(PanelKey { kind, id })
}

fn default_modal_tab(tab: MeasureTab) -> MeasureTab {
    tab
}

impl NativeApp {
    pub(super) fn handle_measurement_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        let editing =
            matches!(&self.ui.modal, Some(Modal::Measurement(state)) if state.input.is_some());
        if editing {
            match ev.key {
                Key::Esc => {
                    self.execute_measure_action(MeasureAction::CancelInput);
                    return;
                }
                Key::Enter => {
                    let _ = self.commit_measure_input();
                    return;
                }
                _ => {}
            }
            if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
                && let Some((_, input)) = state.input.as_mut()
            {
                input.handle_key(ev, ticks);
            }
            return;
        }
        match ev.key {
            Key::Esc => self.execute_measure_action(MeasureAction::Close),
            Key::Up => self.measure_scroll(-1),
            Key::Down => self.measure_scroll(1),
            _ => {}
        }
    }

    fn measure_scroll(&mut self, delta: i64) {
        if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
            state.list_scroll.scroll_by(delta as i32);
        }
    }

    fn start_measure_input(&mut self, key: MeasureInput) {
        let same = matches!(
            &self.ui.modal,
            Some(Modal::Measurement(state)) if state.input.as_ref().is_some_and(|(active, _)| *active == key)
        );
        if same {
            return;
        }
        if !self.commit_measure_input() {
            return;
        }
        let value = match &key {
            MeasureInput::RecorderName(id) => self
                .session
                .snap
                .recorders
                .iter()
                .find(|recorder| recorder.id == *id)
                .map(|recorder| recorder.name.clone()),
            MeasureInput::RecorderPath(id) => self
                .session
                .snap
                .recorders
                .iter()
                .find(|recorder| recorder.id == *id)
                .map(|recorder| recorder.record_path.clone()),
            MeasureInput::RecorderFilter(id) => self
                .session
                .snap
                .recorders
                .iter()
                .find(|recorder| recorder.id == *id)
                .map(|recorder| recorder.filter_text.clone()),
            MeasureInput::FilterName(id) => match &self.ui.modal {
                Some(Modal::Measurement(state)) => state
                    .filters
                    .iter()
                    .find(|filter| filter.id == *id)
                    .map(|filter| filter.name.clone()),
                _ => None,
            },
            MeasureInput::FilterText(id) => match &self.ui.modal {
                Some(Modal::Measurement(state)) => state
                    .filters
                    .iter()
                    .find(|filter| filter.id == *id)
                    .map(|filter| filter.text.clone()),
                _ => None,
            },
        };
        let Some(value) = value else {
            return;
        };
        if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
            state.input = Some((key, TextInputState::with_text(value)));
            state.error.clear();
        }
    }

    pub(super) fn commit_measure_input(&mut self) -> bool {
        let Some((key, text)) = (match &self.ui.modal {
            Some(Modal::Measurement(state)) => state
                .input
                .as_ref()
                .map(|(key, input)| (key.clone(), input.text().to_string())),
            _ => None,
        }) else {
            return true;
        };
        match key {
            MeasureInput::RecorderName(id) => {
                let trimmed = text.trim().to_string();
                if trimmed.is_empty() {
                    if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                        state.error = "recorder name must not be empty".into();
                    }
                    return false;
                }
                self.session
                    .send(BusCommand::RenameRecorder { id, name: trimmed });
            }
            MeasureInput::RecorderPath(id) => {
                let path = text.trim().to_string();
                self.session.send(BusCommand::SetRecorderPath { id, path });
            }
            MeasureInput::RecorderFilter(id) => {
                let text = text.trim().to_string();
                if id == 1 {
                    self.session.record_filter_text = text.clone();
                }
                self.session.send(BusCommand::SetRecorderFilter {
                    id,
                    filter: parse_record_filter(&text),
                    text,
                });
            }
            MeasureInput::FilterName(id) => {
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
                    && let Some(filter) = state.filters.iter_mut().find(|filter| filter.id == id)
                {
                    filter.name = text.trim().to_string();
                }
            }
            MeasureInput::FilterText(id) => {
                let trimmed = text.trim().to_string();
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
                    && let Some(filter) = state.filters.iter_mut().find(|filter| filter.id == id)
                {
                    filter.text = trimmed.clone();
                }
                let assigned: Vec<u32> = self
                    .ui
                    .recorder_filters
                    .iter()
                    .filter(|(_, filter_id)| **filter_id == id)
                    .map(|(recorder, _)| *recorder)
                    .collect();
                let parsed = parse_record_filter(&trimmed);
                for recorder in assigned {
                    if recorder == 1 {
                        self.session.record_filter_text = trimmed.clone();
                    }
                    self.session.send(BusCommand::SetRecorderFilter {
                        id: recorder,
                        filter: parsed.clone(),
                        text: trimmed.clone(),
                    });
                }
            }
        }
        if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
            state.input = None;
            state.error.clear();
        }
        self.persist_measurement();
        true
    }

    fn persist_measurement(&mut self) {
        if let Some(Modal::Measurement(state)) = self.ui.modal.as_ref() {
            self.ui.filters = state.filters.clone();
        }
        save_measurement_state(&mut self.session, &self.ui);
    }

    pub(super) fn execute_measure_action(&mut self, action: MeasureAction) {
        if matches!(action, MeasureAction::Close) {
            self.persist_measurement();
            self.ui.modal = None;
            return;
        }
        if matches!(action, MeasureAction::CancelInput) {
            if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                state.input = None;
                state.error.clear();
            }
            return;
        }
        if let MeasureAction::StartInput(key) = &action {
            self.start_measure_input(key.clone());
            return;
        }
        if !self.commit_measure_input() {
            return;
        }
        match action {
            MeasureAction::Tab(tab) => {
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.tab = default_modal_tab(tab);
                    state.input = None;
                    state.error.clear();
                    if state.selected_recorder.is_none() {
                        state.selected_recorder = self.session.snap.recorders.first().map(|r| r.id);
                    }
                }
            }
            MeasureAction::RecorderSelect(id) => {
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.selected_recorder = Some(id);
                    state.error.clear();
                }
            }
            MeasureAction::RecorderAdd => {
                self.session.send(BusCommand::AddRecorder {
                    name: String::new(),
                });
                let newest = self.session.snap.recorders.iter().map(|r| r.id).max();
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.selected_recorder = newest;
                    state.error.clear();
                }
            }
            MeasureAction::RecorderToggle(id) => {
                self.session.send(BusCommand::ToggleRecorder { id });
            }
            MeasureAction::RecorderEnable(id, enabled) => {
                self.session
                    .send(BusCommand::SetRecorderEnabled { id, enabled });
            }
            MeasureAction::RecorderDelete(id) => {
                if self.session.snap.recorders.len() <= 1 {
                    if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                        state.error = "keep at least one recorder".into();
                    }
                    return;
                }
                self.session.send(BusCommand::RemoveRecorder { id });
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.selected_recorder = self
                        .session
                        .snap
                        .recorders
                        .iter()
                        .find(|recorder| recorder.id != id)
                        .map(|recorder| recorder.id);
                }
            }
            MeasureAction::RecorderFilterMenu(id) => {
                let filters = match &self.ui.modal {
                    Some(Modal::Measurement(state)) => state.filters.clone(),
                    _ => return,
                };
                let current = self
                    .ui
                    .recorder_filters
                    .get(&id)
                    .cloned()
                    .unwrap_or_default();
                let mut options = vec![(
                    "none".to_string(),
                    current.is_empty(),
                    MenuAction::MeasureCmd(MeasureAction::RecorderSetFilter(id, String::new())),
                )];
                for filter in filters {
                    let active = filter.id == current;
                    let filter_id = filter.id.clone();
                    options.push((
                        filter.name,
                        active,
                        MenuAction::MeasureCmd(MeasureAction::RecorderSetFilter(id, filter_id)),
                    ));
                }
                self.open_dropdown(options);
            }
            MeasureAction::RecorderSetFilter(id, next) => {
                let filters = match &self.ui.modal {
                    Some(Modal::Measurement(state)) => state.filters.clone(),
                    _ => return,
                };
                let selected = filters.iter().find(|filter| filter.id == next);
                if next.is_empty() {
                    self.ui.recorder_filters.remove(&id);
                } else {
                    self.ui.recorder_filters.insert(id, next);
                }
                let text = selected
                    .map(|filter| filter.text.clone())
                    .unwrap_or_default();
                if id == 1 {
                    self.session.record_filter_text = text.clone();
                }
                self.session.send(BusCommand::SetRecorderFilter {
                    id,
                    filter: parse_record_filter(&text),
                    text,
                });
                if let Some(filter) = selected {
                    self.session.send(BusCommand::SetRecorderEnabled {
                        id,
                        enabled: filter.enabled,
                    });
                }
                self.persist_measurement();
            }
            MeasureAction::SlotPrev(slot) | MeasureAction::SlotNext(slot) => {
                let layout = self.ui.layout;
                if slot >= layout.slot_count() {
                    return;
                }
                let mut choices: Vec<super::app::PanelRef> = Vec::new();
                for kind in super::app::PanelKind::ALL {
                    let instances = super::app::panel_instances(&self.session, kind);
                    for (id, _) in instances {
                        choices.push(super::app::PanelRef { kind, id });
                    }
                }
                if choices.is_empty() {
                    return;
                }
                let current = self.ui.slots[layout.index()][slot];
                let index = choices
                    .iter()
                    .position(|choice| *choice == current)
                    .unwrap_or(0);
                let next = if matches!(action, MeasureAction::SlotPrev(_)) {
                    (index + choices.len() - 1) % choices.len()
                } else {
                    (index + 1) % choices.len()
                };
                self.ui.slots[layout.index()][slot] = choices[next];
            }
            MeasureAction::SlotDisconnect(slot) => {
                let layout = self.ui.layout;
                if slot >= layout.slot_count() {
                    return;
                }
                let pref = self.ui.slots[layout.index()][slot];
                let key = PanelKey {
                    kind: pref.kind,
                    id: pref.id,
                };
                if !self.ui.window_disconnected.remove(&key) {
                    self.ui.window_disconnected.insert(key);
                }
                self.persist_measurement();
            }
            MeasureAction::SlotFilterMenu(slot) => {
                let layout = self.ui.layout;
                if slot >= layout.slot_count() {
                    return;
                }
                let pref = self.ui.slots[layout.index()][slot];
                let key = PanelKey {
                    kind: pref.kind,
                    id: pref.id,
                };
                let filters = match &self.ui.modal {
                    Some(Modal::Measurement(state)) => state.filters.clone(),
                    _ => return,
                };
                let current = self
                    .ui
                    .window_filters
                    .get(&key)
                    .cloned()
                    .unwrap_or_default();
                let mut options = vec![(
                    "none".to_string(),
                    current.is_empty(),
                    MenuAction::MeasureCmd(MeasureAction::SlotSetFilter(slot, String::new())),
                )];
                for filter in filters {
                    let active = filter.id == current;
                    let filter_id = filter.id.clone();
                    options.push((
                        filter.name,
                        active,
                        MenuAction::MeasureCmd(MeasureAction::SlotSetFilter(slot, filter_id)),
                    ));
                }
                self.open_dropdown(options);
            }
            MeasureAction::SlotSetFilter(slot, next) => {
                let layout = self.ui.layout;
                if slot >= layout.slot_count() {
                    return;
                }
                let pref = self.ui.slots[layout.index()][slot];
                let key = PanelKey {
                    kind: pref.kind,
                    id: pref.id,
                };
                if next.is_empty() {
                    self.ui.window_filters.remove(&key);
                } else {
                    self.ui.window_filters.insert(key, next);
                }
                self.persist_measurement();
            }
            MeasureAction::FilterAdd => {
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    let mut number = state.filters.len() + 1;
                    while state
                        .filters
                        .iter()
                        .any(|filter| filter.id == format!("filter{number}"))
                    {
                        number += 1;
                    }
                    let id = format!("filter{number}");
                    state.filters.push(NativeFilter {
                        id: id.clone(),
                        name: format!("Filter {number}"),
                        text: String::new(),
                        enabled: true,
                    });
                    state.selected_filter = Some(id);
                    state.error.clear();
                }
                self.persist_measurement();
            }
            MeasureAction::FilterToggle(id) => {
                let mut enabled = None;
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
                    && let Some(filter) = state.filters.iter_mut().find(|filter| filter.id == id)
                {
                    filter.enabled = !filter.enabled;
                    enabled = Some(filter.enabled);
                }
                if let Some(enabled) = enabled {
                    let assigned: Vec<u32> = self
                        .ui
                        .recorder_filters
                        .iter()
                        .filter(|(_, filter_id)| **filter_id == id)
                        .map(|(recorder, _)| *recorder)
                        .collect();
                    for recorder in assigned {
                        self.session.send(BusCommand::SetRecorderEnabled {
                            id: recorder,
                            enabled,
                        });
                    }
                }
                self.persist_measurement();
            }
            MeasureAction::FilterDelete(id) => {
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.filters.retain(|filter| filter.id != id);
                    if state.selected_filter.as_deref() == Some(id.as_str()) {
                        state.selected_filter = state.filters.first().map(|f| f.id.clone());
                    }
                }
                self.ui.recorder_filters.retain(|_, filter| filter != &id);
                self.ui.window_filters.retain(|_, filter| filter != &id);
                self.persist_measurement();
            }
            MeasureAction::Close | MeasureAction::StartInput(_) | MeasureAction::CancelInput => {}
        }
    }

    pub(super) fn handle_measurement_mouse(&mut self, m: MouseEvent) {
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
            if let Some(list) = self.ui.modal_list
                && let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
            {
                state.list_scroll.handle_mouse(list, m);
            }
            return;
        }
        if let MouseKind::Down(button) = m.kind
            && button == MouseButton::Left
        {
            let hit = self.take_modal_hit(m);
            match hit {
                Some(Hit::Measure(action)) => self.execute_measure_action(action),
                None => {
                    let _ = self.commit_measure_input();
                }
                _ => {}
            }
        }
    }
}

fn draw_m_button(
    hits: &mut Vec<(Rect, Hit)>,
    view: &mut View<'_>,
    rect: Rect,
    label: &str,
    style: Style,
    action: MeasureAction,
    enabled: bool,
) {
    if rect.is_empty() {
        return;
    }
    super::theme::render_button(view, rect, label, style, enabled);
    hits.push((rect, Hit::Measure(action)));
}

#[allow(clippy::too_many_arguments)]
fn draw_m_field(
    view: &mut View<'_>,
    rect: Rect,
    state: &mut MeasurementModal,
    key: MeasureInput,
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
    if active && let Some((_, input)) = state.input.as_mut() {
        let options = TextInputOptions::default()
            .styles(
                Style::new().fg(p.text),
                Style::new().fg(p.strong).bg(p.accent_bg),
                Style::new().fg(p.dim),
                Style::new().fg(p.background).bg(p.accent),
            )
            .background(Style::new().fg(p.text).bg(p.input));
        input.render(view, rect, ticks, &options);
        hits.push((rect, Hit::Measure(MeasureAction::StartInput(key))));
        return;
    }
    view.print(
        rect.x,
        rect.y,
        &TableState::clip_text(&format!("[{display}]"), rect.w),
        Style::new()
            .fg(if placeholder { p.dim } else { p.text })
            .bg(p.input),
    );
    hits.push((rect, Hit::Measure(MeasureAction::StartInput(key))));
}

pub(super) fn draw_measurement_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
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
    let error_style = Style::new().fg(p.error).bold();
    let recorder_filter_map = ui.recorder_filters.clone();
    let layout = ui.layout;
    let layout_slots = ui.slots[layout.index()];
    let window_filters = ui.window_filters.clone();
    let window_disconnected = ui.window_disconnected.clone();
    let title = format!(
        " Measurement Setup  ·  {} recorder{} ",
        app.snap.recorders.len(),
        if app.snap.recorders.len() == 1 {
            ""
        } else {
            "s"
        }
    );
    view.print(
        rect.x + 1,
        rect.y,
        &title,
        role_style(p, Role::ModalMeasurement),
    );
    let close_x = rect.right().saturating_sub(8);

    let (hits, list_rect, detail_rect) = {
        let Some(Modal::Measurement(state)) = ui.modal.as_mut() else {
            return;
        };
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        let mut list_rect_out = None;
        let mut detail_rect_out = None;
        draw_m_button(
            &mut hits,
            view,
            Rect::new(close_x, rect.y, 7, 1),
            "Esc",
            btn,
            MeasureAction::Close,
            true,
        );
        let tabs = [
            ("Recorders", MeasureTab::Recorders),
            ("Pages & filters", MeasureTab::Pages),
        ];
        let mut tx = rect.x + 1;
        let tab_y = rect.y + 1;
        for (label, tab) in tabs {
            let active = state.tab == tab;
            let text = format!("{}{}", if active { "▸ " } else { "  " }, label);
            let w = (text_width(&text) + 1) as u16;
            if active {
                view.fill_bg(Rect::new(tx, tab_y, w, 1), p.panel_alt);
            }
            view.print(
                tx + 1,
                tab_y,
                &text,
                if active {
                    Style::new().fg(p.accent).bold()
                } else {
                    st(p.muted)
                },
            );
            hits.push((
                Rect::new(tx, tab_y, w, 1),
                Hit::Measure(MeasureAction::Tab(tab)),
            ));
            tx += w + 1;
        }
        view.hline(
            rect.x + 1,
            tab_y + 1,
            rect.w.saturating_sub(2),
            Line::thin(p.border_soft),
        );
        let body = Rect::new(
            rect.x + 2,
            tab_y + 2,
            rect.w.saturating_sub(4),
            rect.bottom().saturating_sub(tab_y + 3),
        );
        match state.tab {
            MeasureTab::Recorders => {
                draw_recorders_tab(
                    app,
                    state,
                    &recorder_filter_map,
                    view,
                    body,
                    p,
                    ticks,
                    &mut hits,
                    &mut list_rect_out,
                    &mut detail_rect_out,
                );
            }
            MeasureTab::Pages => {
                draw_pages_tab(
                    app,
                    state,
                    layout,
                    &layout_slots,
                    &window_filters,
                    &window_disconnected,
                    view,
                    body,
                    p,
                    ticks,
                    &mut hits,
                    &mut list_rect_out,
                );
            }
        }
        if !state.error.is_empty() {
            view.print(
                rect.x + 2,
                rect.bottom().saturating_sub(1),
                &TableState::clip_text(
                    &format!(" error: {}", state.error),
                    rect.w.saturating_sub(4),
                ),
                error_style,
            );
        } else {
            view.print(
                rect.x + 2,
                rect.bottom().saturating_sub(1),
                &TableState::clip_text(
                    match state.tab {
                        MeasureTab::Recorders => {
                            "Each recorder has its own filter and file; Start/Stop and Connect/Disconnect apply only to it."
                        }
                        MeasureTab::Pages => {
                            "Input filters and Disconnect apply to the visible panel instances; saved with the project."
                        }
                    },
                    rect.w.saturating_sub(4),
                ),
                st(p.dim),
            );
        }
        (hits, list_rect_out, detail_rect_out)
    };
    ui.hits.extend(hits);
    ui.modal_list = list_rect;
    ui.modal_detail = detail_rect;
}

#[allow(clippy::too_many_arguments)]
fn draw_recorders_tab(
    app: &Session,
    state: &mut MeasurementModal,
    recorder_filter_map: &std::collections::HashMap<u32, String>,
    view: &mut View<'_>,
    body: Rect,
    p: &Palette,
    ticks: u64,
    hits: &mut Vec<(Rect, Hit)>,
    list_rect_out: &mut Option<Rect>,
    detail_rect_out: &mut Option<Rect>,
) {
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let danger = Style::new().fg(p.error).bg(p.button);
    let bold = Style::new().fg(p.strong).bold();
    draw_m_button(
        hits,
        view,
        Rect::new(body.x, body.y, 15, 1),
        "+ New Recorder",
        primary,
        MeasureAction::RecorderAdd,
        true,
    );
    let list_y = body.y + 2;
    let list_h = body.h.saturating_sub(2).clamp(3, 12);
    let list = Rect::new(body.x, list_y, 25.min(body.w / 3).max(18), list_h);
    let detail = Rect::new(
        list.right() + 2,
        body.y,
        body.right().saturating_sub(list.right() + 3),
        body.h,
    );
    *list_rect_out = Some(list);
    *detail_rect_out = Some(detail);
    view.fill_bg(list, p.table_row);
    view.vline(list.right(), list.y, list.h, Line::thin(p.border_soft));
    view.print(list.x + 1, list.y, " Recorders", st(p.muted));
    let rows_y = list.y + 1;
    let rows_h = list.h.saturating_sub(1);
    let recorders = &app.snap.recorders;
    state.list_scroll.set_len(recorders.len());
    state.list_scroll.set_viewport(rows_h);
    if state.selected_recorder.is_none() {
        state.selected_recorder = recorders.first().map(|recorder| recorder.id);
    }
    let selected_index = state
        .selected_recorder
        .and_then(|id| recorders.iter().position(|recorder| recorder.id == id));
    if let Some(index) = selected_index {
        state.list_scroll.ensure_visible(index);
    }
    let offset = state.list_scroll.offset();
    let visible = state.list_scroll.visible_range();
    for (index, recorder) in recorders
        .iter()
        .enumerate()
        .skip(visible.start)
        .take(visible.len())
    {
        let y = rows_y + (index - offset) as u16;
        if y >= list.bottom() {
            break;
        }
        let rect = Rect::new(list.x, y, list.w, 1);
        if state.selected_recorder == Some(recorder.id) {
            view.fill_bg(rect, p.selection_row);
        }
        let state_text = if !recorder.enabled {
            "off"
        } else if recorder.recording {
            "REC"
        } else {
            "idle"
        };
        view.print(
            list.x + 1,
            y,
            &TableState::clip_text(
                &format!("{}  [{}]", recorder.name, state_text),
                list.w.saturating_sub(2),
            ),
            if state.selected_recorder == Some(recorder.id) {
                bold
            } else {
                st(p.text)
            },
        );
        hits.push((
            rect,
            Hit::Measure(MeasureAction::RecorderSelect(recorder.id)),
        ));
    }
    if recorders.is_empty() {
        view.print(list.x + 1, rows_y, "No recorders.", st(p.dim));
    } else if state.list_scroll.can_scroll() {
        state.list_scroll.draw_scrollbar(
            view,
            Rect::new(list.right() - 1, rows_y, 1, rows_h),
            Style::new().fg(p.border_soft).bg(p.table_row),
            Style::new().fg(p.dim),
        );
    }
    let Some(recorder) = state
        .selected_recorder
        .and_then(|id| recorders.iter().find(|recorder| recorder.id == id).cloned())
    else {
        view.print(detail.x, detail.y, "Select a recorder.", st(p.dim));
        return;
    };
    let mut y = detail.y;
    view.print(
        detail.x,
        y,
        &TableState::clip_text(
            &format!(
                " Recorder · {}  [{}]",
                recorder.name,
                if recorder.recording {
                    "recording"
                } else if recorder.enabled {
                    "connected"
                } else {
                    "disconnected"
                }
            ),
            detail.w,
        ),
        bold,
    );
    view.hline(
        detail.x,
        y + 1,
        detail.w.saturating_sub(1),
        Line::thin(p.border_soft),
    );
    y += 2;
    view.print(detail.x, y, "Name", st(p.muted));
    let name_rect = Rect::new(detail.x + 10, y, 28.min(detail.w.saturating_sub(12)), 1);
    draw_m_field(
        view,
        name_rect,
        state,
        MeasureInput::RecorderName(recorder.id),
        &recorder.name,
        recorder.name.is_empty(),
        p,
        ticks,
        hits,
    );
    y += 1;
    view.print(detail.x, y, "File", st(p.muted));
    let path_rect = Rect::new(detail.x + 10, y, detail.w.saturating_sub(12), 1);
    let path_display = if recorder.record_path.is_empty() {
        "Record/run_{date}_{time}.asc".to_string()
    } else {
        recorder.record_path.clone()
    };
    draw_m_field(
        view,
        path_rect,
        state,
        MeasureInput::RecorderPath(recorder.id),
        &path_display,
        recorder.record_path.is_empty(),
        p,
        ticks,
        hits,
    );
    y += 1;
    view.print(detail.x, y, "Ids/FR", st(p.muted));
    let filter_rect = Rect::new(detail.x + 10, y, detail.w.saturating_sub(12), 1);
    let filter_display = if recorder.filter_text.is_empty() {
        "100, CAN1:3F4x, FR0:13".to_string()
    } else {
        recorder.filter_text.clone()
    };
    draw_m_field(
        view,
        filter_rect,
        state,
        MeasureInput::RecorderFilter(recorder.id),
        &filter_display,
        recorder.filter_text.is_empty(),
        p,
        ticks,
        hits,
    );
    y += 1;
    view.print(detail.x, y, "Input filter", st(p.muted));
    let assigned = recorder_filter_map
        .get(&recorder.id)
        .and_then(|id| state.filters.iter().find(|filter| &filter.id == id))
        .map(|filter| filter.name.clone())
        .unwrap_or_else(|| "none".to_string());
    let filter_label = format!("Filter: {assigned} ▾");
    let fw = (text_width(&filter_label) + 2) as u16;
    draw_m_button(
        hits,
        view,
        Rect::new(detail.x + 13, y, fw.min(detail.w.saturating_sub(14)), 1),
        &filter_label,
        btn,
        MeasureAction::RecorderFilterMenu(recorder.id),
        true,
    );
    y += 1;
    view.print(
        detail.x,
        y,
        &TableState::clip_text(
            &format!(
                "State: {} · Last: {}",
                if !recorder.enabled {
                    "Disconnected"
                } else if recorder.recording {
                    "Recording"
                } else {
                    "Idle"
                },
                if recorder.last_record.is_empty() {
                    "nothing written yet"
                } else {
                    recorder.last_record.as_str()
                }
            ),
            detail.w,
        ),
        st(p.muted),
    );
    y += 1;
    let mut bx = detail.x;
    let label = if recorder.recording { "Stop" } else { "Start" };
    draw_m_button(
        hits,
        view,
        Rect::new(bx, y, 7, 1),
        label,
        primary,
        MeasureAction::RecorderToggle(recorder.id),
        recorder.enabled,
    );
    bx += 8;
    let connect_label = if recorder.enabled {
        "Disconnect"
    } else {
        "Connect"
    };
    draw_m_button(
        hits,
        view,
        Rect::new(bx, y, 10, 1),
        connect_label,
        if recorder.enabled { btn } else { primary },
        MeasureAction::RecorderEnable(recorder.id, !recorder.enabled),
        true,
    );
    bx += 11;
    draw_m_button(
        hits,
        view,
        Rect::new(bx, y, 6, 1),
        "Delete",
        danger,
        MeasureAction::RecorderDelete(recorder.id),
        recorders.len() > 1,
    );
    y += 1;
    view.print(
        detail.x,
        y,
        &TableState::clip_text(
            "Fields: {date} {time} {index}; no code appends a timestamp.",
            detail.w,
        ),
        st(p.dim),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_pages_tab(
    app: &Session,
    state: &mut MeasurementModal,
    layout: super::app::LayoutId,
    layout_slots: &[PanelRef; 4],
    window_filters: &std::collections::HashMap<PanelKey, String>,
    window_disconnected: &std::collections::HashSet<PanelKey>,
    view: &mut View<'_>,
    body: Rect,
    p: &Palette,
    ticks: u64,
    hits: &mut Vec<(Rect, Hit)>,
    list_rect_out: &mut Option<Rect>,
) {
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let accent = Style::new().fg(p.accent).bg(p.button);
    let bold = Style::new().fg(p.strong).bold();
    let mut y = body.y;
    draw_m_button(
        hits,
        view,
        Rect::new(body.x, y, 12, 1),
        "+ New Filter",
        primary,
        MeasureAction::FilterAdd,
        true,
    );
    view.print(
        body.x + 14,
        y,
        "CAN id / FR slot filters, e.g. 100, CAN1:3F4x, FR0:13",
        st(p.muted),
    );
    y += 1;
    let filter_h = state.filters.len().clamp(1, 4) as u16;
    view.print(body.x, y, "On Name             Filter text", st(p.muted));
    y += 1;
    if state.filters.is_empty() {
        view.print(body.x, y, "(no named filters)", st(p.dim));
    } else {
        let filters = state.filters.clone();
        for (index, filter) in filters.iter().take(4).enumerate() {
            let ry = y + index as u16;
            let selected = state.selected_filter.as_deref() == Some(filter.id.as_str());
            if selected {
                view.fill_bg(Rect::new(body.x, ry, body.w, 1), p.selection_row);
            }
            view.print(
                body.x,
                ry,
                if filter.enabled { "[x]" } else { "[ ]" },
                if filter.enabled {
                    Style::new().fg(p.accent).bold()
                } else {
                    st(p.dim)
                },
            );
            hits.push((
                Rect::new(body.x, ry, 3, 1),
                Hit::Measure(MeasureAction::FilterToggle(filter.id.clone())),
            ));
            let name_rect = Rect::new(body.x + 4, ry, 16, 1);
            draw_m_field(
                view,
                name_rect,
                state,
                MeasureInput::FilterName(filter.id.clone()),
                &filter.name,
                filter.name.is_empty(),
                p,
                ticks,
                hits,
            );
            let text_rect = Rect::new(body.x + 21, ry, body.w.saturating_sub(26), 1);
            draw_m_field(
                view,
                text_rect,
                state,
                MeasureInput::FilterText(filter.id.clone()),
                if filter.text.is_empty() {
                    "(match everything)"
                } else {
                    &filter.text
                },
                filter.text.is_empty(),
                p,
                ticks,
                hits,
            );
            let del = Rect::new(body.right().saturating_sub(2), ry, 1, 1);
            view.print(del.x, del.y, "×", Style::new().fg(p.error).bold());
            hits.push((
                del,
                Hit::Measure(MeasureAction::FilterDelete(filter.id.clone())),
            ));
        }
    }
    y += filter_h.max(1).min(state.filters.len().max(1) as u16) + 1;

    view.print(
        body.x,
        y,
        &format!("{} · slots", layout.label()),
        st(p.muted),
    );
    y += 1;
    view.print(
        body.x,
        y,
        "Slot Panel                Link      Filter",
        st(p.muted),
    );
    y += 1;
    let slot_count = layout.slot_count();
    let slots_rect = Rect::new(body.x, y, body.w, body.bottom().saturating_sub(y));
    *list_rect_out = Some(slots_rect);
    for (slot, pref) in layout_slots.iter().take(slot_count).enumerate() {
        let ry = y + slot as u16;
        if ry >= body.bottom() {
            break;
        }
        let pref = *pref;
        let title = super::app::panel_title(app, pref);
        view.fill_bg(Rect::new(body.x, ry, body.w, 1), p.panel_alt);
        view.print(
            body.x,
            ry,
            &format!(
                " {:<4} {}",
                layout.slot_labels()[slot],
                TableState::clip_text(&title, 20)
            ),
            bold,
        );
        let key = PanelKey {
            kind: pref.kind,
            id: pref.id,
        };
        let assigned = window_filters
            .get(&key)
            .and_then(|id| state.filters.iter().find(|filter| &filter.id == id));
        let disconnected =
            window_disconnected.contains(&key) || assigned.is_some_and(|filter| !filter.enabled);
        let filter_name = assigned
            .map(|filter| {
                if filter.enabled {
                    filter.name.clone()
                } else {
                    format!("{} (off)", filter.name)
                }
            })
            .unwrap_or_else(|| "none".to_string());
        let link_x = body.x + 27;
        view.print(
            link_x,
            ry,
            if disconnected { "disconn" } else { "connect" },
            if disconnected {
                Style::new().fg(p.warning).bold()
            } else {
                st(p.muted)
            },
        );
        let filter_x = body.x + 37;
        let filter_w = 20u16.min(body.w.saturating_sub(37 + 28));
        if filter_w >= 4 {
            let label = format!("{} ▾", TableState::clip_text(&filter_name, filter_w - 2));
            view.print(
                filter_x,
                ry,
                &label,
                if filter_name == "none" {
                    st(p.muted)
                } else {
                    Style::new().fg(p.accent).bold()
                },
            );
            hits.push((
                Rect::new(filter_x, ry, filter_w, 1),
                Hit::Measure(MeasureAction::SlotFilterMenu(slot)),
            ));
        }
        let mut bx = body.right().saturating_sub(26);
        for (label, action, style) in [
            ("Prev", MeasureAction::SlotPrev(slot), btn),
            ("Next", MeasureAction::SlotNext(slot), btn),
            (
                if disconnected {
                    "Connect"
                } else {
                    "Disconnect"
                },
                MeasureAction::SlotDisconnect(slot),
                if disconnected { primary } else { accent },
            ),
        ] {
            let w = (text_width(label) + 2) as u16;
            if bx + w > body.right() {
                break;
            }
            draw_m_button(
                hits,
                view,
                Rect::new(bx, ry, w, 1),
                label,
                style,
                action,
                true,
            );
            bx += w + 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measurement_filters_parse_ids_channels_slots_and_match_targets() {
        let filter = MeasurementFilter::parse("100, CAN1:3F4x; FR0:13 xyz");
        assert_eq!(
            filter.tokens,
            vec![
                FilterToken::Can {
                    channel: None,
                    id: 0x100,
                    ext: false,
                },
                FilterToken::Can {
                    channel: Some(0),
                    id: 0x3F4,
                    ext: true,
                },
                FilterToken::Fr { bus: 0, slot: 13 },
            ]
        );
        assert!(filter.matches(Some(FilterTarget::Can {
            ch: 1,
            id: 0x100,
            ext: false,
        })));
        assert!(filter.matches(Some(FilterTarget::Can {
            ch: 0,
            id: 0x3F4,
            ext: true,
        })));
        assert!(!filter.matches(Some(FilterTarget::Can {
            ch: 1,
            id: 0x3F4,
            ext: true,
        })));
        assert!(!filter.matches(Some(FilterTarget::Can {
            ch: 0,
            id: 0x3F4,
            ext: false,
        })));
        assert!(filter.matches(Some(FilterTarget::Fr { bus: 0, slot: 13 })));
        assert!(!filter.matches(Some(FilterTarget::Fr { bus: 1, slot: 13 })));
        assert!(!filter.matches(None));
        assert!(MeasurementFilter::parse("  ").matches(None));
        assert!(MeasurementFilter::parse("0").is_empty());
    }
}
