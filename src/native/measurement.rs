//! Measurement Setup window: recorders, page/filter assignments and shared
//! named filters/input filters.

use canvat::{
    Key, KeyEvent, Line, MenuItem, MouseButton, MouseEvent, MouseKind, Rect, ScrollState, Style,
    TableState, TextInputOptions, TextInputState, TreeEvent, TreeKey, TreeNode, TreeState, View,
    text_width,
};

use super::app::{Hit, MenuAction, Modal, NativeApp, PanelKey, PanelKind, PanelRef, Ui};
use super::theme::{Palette, Role, role_style, st};
use crate::app::App as Session;
use crate::bus::{BusCommand, WriteKind};
use crate::observation::{
    ObservationConfig, ObservationConsumer, ObservationExpressionFilter, ObservationPlan,
    ObservationQuery, ObservationRecorderText, ObservationSeverity,
};
use crate::workspace::ObserverWindowKind;

pub(super) const FILTER_FORMAT_KEY: &str = "nativeMeasurement";

pub(super) use crate::observation::{
    FrameFilter, ObservationFilter as NativeFilter, filter_branch_enabled, filter_branch_text,
    filter_chain, filter_exists, filter_in_branch, filter_path_name, filter_tree_order,
    parse_frame_filter_text, sanitize_filters,
};

pub(super) fn record_filter_for_chain(
    filters: &[NativeFilter],
    id: &str,
) -> crate::recorder::RecordFilter {
    let mut out = crate::recorder::RecordFilter::default();
    for filter in filter_chain(filters, id) {
        out = out.intersect(
            &parse_frame_filter_text(&filter.text)
                .filter
                .to_record_filter(),
        );
    }
    out
}

fn panel_consumer_label(session: &Session, key: PanelKey) -> String {
    let title = super::app::panel_title(
        session,
        PanelRef {
            kind: key.kind,
            id: key.id,
        },
    );
    if key.kind.is_multi() {
        format!("Panel {} \"{}\"", key.kind.label(), title)
    } else {
        format!("Panel {}", key.kind.label())
    }
}

fn observation_config(session: &Session, ui: &Ui) -> ObservationConfig {
    let mut consumers = Vec::new();
    for kind in PanelKind::ALL {
        for (id, _) in super::app::panel_instances(session, kind) {
            let key = PanelKey { kind, id };
            consumers.push(ObservationConsumer {
                key: panel_key_text(key),
                label: panel_consumer_label(session, key),
                filter: ui.window_filters.get(&key).cloned(),
                disconnected: ui.window_disconnected.contains(&key),
            });
        }
    }
    let mut recorder_texts = Vec::new();
    for recorder in &session.snap.recorders {
        consumers.push(ObservationConsumer {
            key: format!("Recorder:{}", recorder.id),
            label: format!("Recorder \"{}\"", recorder.name),
            filter: ui.recorder_filters.get(&recorder.id).cloned(),
            disconnected: !recorder.enabled,
        });
        if !ui.recorder_filters.contains_key(&recorder.id)
            && !recorder.filter_text.trim().is_empty()
        {
            recorder_texts.push(ObservationRecorderText {
                label: format!("Recorder \"{}\"", recorder.name),
                text: recorder.filter_text.clone(),
            });
        }
    }
    let mut panel_filters = Vec::new();
    let mut panel_queries = Vec::new();
    for (key, filter) in &ui.panel_filters {
        if let Some(scope) = super::filter::panel_scope(key.kind) {
            panel_filters.push(ObservationExpressionFilter {
                label: format!("{} advanced filter", panel_consumer_label(session, *key)),
                scope,
                filter: filter.clone(),
            });
        }
    }
    for (key, query) in &ui.queries {
        if query.trim().is_empty() {
            continue;
        }
        if let Some(scope) = super::filter::panel_scope(key.kind) {
            panel_queries.push(ObservationQuery {
                label: format!("{} search", panel_consumer_label(session, *key)),
                scope,
                query: query.clone(),
            });
        }
    }
    ObservationConfig {
        filters: ui.filters.clone(),
        consumers,
        panel_filters,
        panel_queries,
        recorder_texts,
        derived: session.derived_defs.clone(),
        triggers: session.snap.triggers.clone(),
        sysvars: session
            .snap
            .sysvars
            .iter()
            .map(|view| view.def.key())
            .collect(),
        recorder_ids: session.snap.recorders.iter().map(|r| r.id).collect(),
        generator_can: session
            .snap
            .tx
            .iter()
            .map(|tx| (tx.channel, tx.id))
            .collect(),
        generator_fr: session
            .snap
            .fr_tx
            .iter()
            .map(|tx| (tx.bus, tx.slot))
            .collect(),
    }
}

pub(super) fn compile_observation_plan(session: &Session, ui: &Ui) -> ObservationPlan {
    ObservationPlan::compile(&observation_config(session, ui))
}

fn log_observation_plan_issues(session: &mut Session, plan: &ObservationPlan) -> (usize, usize) {
    let issues = &plan.issues;
    for issue in issues.iter().take(12) {
        let kind = match issue.severity {
            ObservationSeverity::Error => WriteKind::Error,
            ObservationSeverity::Warning => WriteKind::Warning,
        };
        session.log_status(kind, format!("observation: {}", issue.text()));
    }
    if issues.len() > 12 {
        session.log_status(
            WriteKind::Warning,
            format!("observation: ... {} more issue(s)", issues.len() - 12),
        );
    }
    (plan.errors(), plan.warnings())
}

pub(super) fn plan_summary(plan: &ObservationPlan) -> String {
    format!(
        "{} error{}, {} warning{}",
        plan.errors(),
        if plan.errors() == 1 { "" } else { "s" },
        plan.warnings(),
        if plan.warnings() == 1 { "" } else { "s" }
    )
}

/// One selectable row of the Pages manager: a filter branch, a panel instance
/// or a recorder module.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum PageItem {
    /// The Simulation / Replay source at the root of the Pages tree.
    Root,
    Filter(String),
    Panel(PanelKey),
    Recorder(u32),
}

const TREE_ROOT_KEY: TreeKey = 0;
const TREE_PANEL_TAG: u64 = 0x1000_0000_0000_0000;
const TREE_RECORDER_TAG: u64 = 0x2000_0000_0000_0000;
const TREE_FILTER_TAG: u64 = 0x3000_0000_0000_0000;
const TREE_KEY_PAYLOAD: u64 = 0x0fff_ffff_ffff_ffff;

fn filter_tree_key(id: &str) -> TreeKey {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    TREE_FILTER_TAG | (hash & TREE_KEY_PAYLOAD)
}

fn panel_tree_key(key: PanelKey) -> TreeKey {
    let kind = PanelKind::ALL
        .iter()
        .position(|candidate| *candidate == key.kind)
        .unwrap_or(0) as u64;
    TREE_PANEL_TAG | (kind << 32) | u64::from(key.id)
}

fn recorder_tree_key(id: u32) -> TreeKey {
    TREE_RECORDER_TAG | u64::from(id)
}

pub(super) fn page_item_key(item: &PageItem) -> TreeKey {
    match item {
        PageItem::Root => TREE_ROOT_KEY,
        PageItem::Filter(id) => filter_tree_key(id),
        PageItem::Panel(key) => panel_tree_key(*key),
        PageItem::Recorder(id) => recorder_tree_key(*id),
    }
}

fn page_item_from_key(key: TreeKey, filters: &[NativeFilter]) -> Option<PageItem> {
    if key == TREE_ROOT_KEY {
        return Some(PageItem::Root);
    }
    let tag = key & 0xf000_0000_0000_0000;
    let payload = key & TREE_KEY_PAYLOAD;
    if tag == TREE_PANEL_TAG {
        let kind = *PanelKind::ALL.get((payload >> 32) as usize)?;
        let id = (payload & 0xffff_ffff) as u32;
        Some(PageItem::Panel(PanelKey { kind, id }))
    } else if tag == TREE_RECORDER_TAG {
        Some(PageItem::Recorder(payload as u32))
    } else if tag == TREE_FILTER_TAG {
        filters
            .iter()
            .find(|filter| filter_tree_key(&filter.id) == key)
            .map(|filter| PageItem::Filter(filter.id.clone()))
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageDropEffect {
    Nest,
    AssignFilter,
    Direct,
    TopLevel,
}

impl PageDropEffect {
    fn short(self) -> &'static str {
        match self {
            PageDropEffect::Nest => "nest",
            PageDropEffect::AssignFilter => "assign",
            PageDropEffect::Direct => "direct",
            PageDropEffect::TopLevel => "top",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            PageDropEffect::Nest => "nest under",
            PageDropEffect::AssignFilter => "assign to",
            PageDropEffect::Direct => "make direct",
            PageDropEffect::TopLevel => "move to top level",
        }
    }
}

/// A panel row/signal address tested against an input filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FilterTarget {
    Can { ch: u8, id: u32, ext: bool },
    Fr { bus: u8, slot: u16 },
}

#[derive(Clone, Debug, Default)]
pub(super) struct MeasurementFilter {
    /// One OR-list per non-empty filter in an ancestor chain; separate levels
    /// combine with AND.
    groups: Vec<FrameFilter>,
}

impl MeasurementFilter {
    #[cfg(test)]
    pub(super) fn parse(text: &str) -> Self {
        let filter = parse_frame_filter_text(text).filter;
        Self {
            groups: if filter.is_empty() {
                Vec::new()
            } else {
                vec![filter]
            },
        }
    }

    pub(super) fn from_chain<'a>(texts: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            groups: texts
                .into_iter()
                .map(|text| parse_frame_filter_text(text).filter)
                .filter(|filter| !filter.is_empty())
                .collect(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub(super) fn matches(&self, target: Option<FilterTarget>) -> bool {
        if self.groups.is_empty() {
            return true;
        }
        let Some(target) = target else {
            return false;
        };
        self.groups.iter().all(|group| match target {
            FilterTarget::Can { ch, id, ext } => group.matches_can(ch, id, ext),
            FilterTarget::Fr { bus, slot } => group.matches_fr(bus, slot),
        })
    }
}

/// The effective input filter of a panel: every non-empty filter on its
/// assigned branch applies, combined with AND.
pub(super) fn window_filter(ui: &Ui, key: PanelKey) -> Option<MeasurementFilter> {
    let id = ui.window_filters.get(&key)?;
    if !filter_exists(&ui.filters, id) {
        return None;
    }
    let chain = filter_chain(&ui.filters, id);
    Some(MeasurementFilter::from_chain(
        chain.iter().map(|filter| filter.text.as_str()),
    ))
}

/// Stable signature of the input-filter branch behind a panel, for caches.
pub(super) fn window_filter_signature(ui: &Ui, key: PanelKey) -> String {
    let Some(id) = ui.window_filters.get(&key) else {
        return String::new();
    };
    let chain = filter_chain(&ui.filters, id);
    if chain.is_empty() {
        return format!("missing:{id}");
    }
    chain
        .iter()
        .map(|filter| {
            format!(
                "{}:{}:{}:{}",
                filter.id,
                filter.enabled as u8,
                filter.text.trim(),
                filter.name.trim()
            )
        })
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

/// A panel is disconnected when explicitly switched off or when any filter on
/// its assigned branch is disabled.
pub(super) fn window_is_disconnected(ui: &Ui, key: PanelKey) -> bool {
    if ui.window_disconnected.contains(&key) {
        return true;
    }
    let Some(id) = ui.window_filters.get(&key) else {
        return false;
    };
    !filter_branch_enabled(&ui.filters, id)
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
    PanelName(PanelKey),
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
    RecorderOpen(u32),
    PageSelect(PageItem),
    PageDrop(PageItem, PageItem),
    FilterAdd,
    FilterAddChild,
    FilterToggle(String),
    FilterDelete(String),
    FilterSetParent(String, Option<String>),
    FilterParentMenu(String),
    PanelAdd(PanelKind),
    PanelFilterMenu(PanelKey),
    PanelSetFilter(PanelKey, String),
    PanelToggleDisconnect(PanelKey),
    PanelSlotMenu(PanelKey),
    PanelSetSlot(PanelKey, usize),
    PanelDelete(PanelKey),
}

pub(super) struct MeasurementModal {
    pub tab: MeasureTab,
    pub selected_recorder: Option<u32>,
    pub selected_page: Option<PageItem>,
    pub input: Option<(MeasureInput, TextInputState)>,
    pub error: String,
    pub list_scroll: ScrollState,
    pub filters: Vec<NativeFilter>,
    pub tree: TreeState,
    pub seen_tree_keys: std::collections::HashSet<TreeKey>,
    pub drag_source: Option<PageItem>,
    pub drag_start: Option<(u16, u16)>,
    pub drag_pointer: Option<(u16, u16)>,
    pub last_drag_scroll_tick: u64,
    pub drag_active: bool,
    pub drag_hover: Option<PageItem>,
}

impl MeasurementModal {
    pub(super) fn new(ui: &Ui, tab: MeasureTab) -> Self {
        let selected_recorder = ui.recorder_filters.keys().copied().min().or(None);
        let selected_page = ui
            .filters
            .first()
            .map(|filter| PageItem::Filter(filter.id.clone()));
        Self {
            tab,
            selected_recorder,
            selected_page,
            input: None,
            error: String::new(),
            list_scroll: ScrollState::new(),
            filters: ui.filters.clone(),
            tree: TreeState::new(),
            seen_tree_keys: std::collections::HashSet::new(),
            drag_source: None,
            drag_start: None,
            drag_pointer: None,
            last_drag_scroll_tick: 0,
            drag_active: false,
            drag_hover: None,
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
        && let Ok(mut filters) = serde_json::from_value::<Vec<NativeFilter>>(filters.clone())
    {
        sanitize_filters(&mut filters);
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

fn observer_kind(kind: PanelKind) -> Option<ObserverWindowKind> {
    match kind {
        PanelKind::Trace => Some(ObserverWindowKind::Trace),
        PanelKind::Messages => Some(ObserverWindowKind::Messages),
        PanelKind::Graphic => Some(ObserverWindowKind::Graphic),
        PanelKind::Values => Some(ObserverWindowKind::Values),
        PanelKind::State => Some(ObserverWindowKind::State),
        _ => None,
    }
}

fn panel_exists(app: &Session, key: PanelKey) -> bool {
    super::app::panel_instances(app, key.kind)
        .iter()
        .any(|(id, _)| *id == key.id)
}

fn slot_replacement(
    app: &Session,
    layout: super::app::LayoutId,
    slots: &[PanelRef; 4],
    slot: usize,
    removed: PanelKey,
) -> PanelRef {
    let used: Vec<PanelRef> = (0..layout.slot_count())
        .filter(|&index| index != slot)
        .map(|index| slots[index])
        .collect();
    for kind in std::iter::once(removed.kind).chain(PanelKind::ALL) {
        for (id, _) in super::app::panel_instances(app, kind) {
            if kind == removed.kind && id == removed.id {
                continue;
            }
            let pref = PanelRef { kind, id };
            if !used.contains(&pref) {
                return pref;
            }
        }
    }
    super::app::first_ref(app, removed.kind)
}

fn unique_filter_identity(filters: &[NativeFilter]) -> (String, usize) {
    let mut number = filters.len() + 1;
    loop {
        let id = format!("filter{number}");
        if !filters.iter().any(|filter| filter.id == id) {
            return (id, number);
        }
        number += 1;
    }
}

fn filter_assignment_name(filters: &[NativeFilter], id: &str) -> String {
    if filter_exists(filters, id) {
        filter_path_name(filters, id)
    } else {
        format!("{id} (missing)")
    }
}

fn filter_choice_options(
    filters: &[NativeFilter],
    current: &str,
    action: impl Fn(String) -> MeasureAction,
) -> Vec<(String, bool, MenuAction)> {
    let mut options = vec![(
        "none".to_string(),
        current.is_empty(),
        MenuAction::MeasureCmd(action(String::new())),
    )];
    for (id, _) in filter_tree_order(filters) {
        let active = id == current;
        let name = filter_path_name(filters, &id);
        let label = if filter_branch_enabled(filters, &id) {
            name
        } else {
            format!("{name} (off)")
        };
        options.push((label, active, MenuAction::MeasureCmd(action(id))));
    }
    options
}

fn page_drop_effect(
    source: &PageItem,
    target: &PageItem,
    filters: &[NativeFilter],
) -> Result<PageDropEffect, &'static str> {
    if matches!(source, PageItem::Root) {
        return Err("the source cannot be dragged");
    }
    match (source, target) {
        (_, PageItem::Root) => match source {
            PageItem::Filter(id) => {
                filters
                    .iter()
                    .find(|filter| &filter.id == id)
                    .ok_or("filter not found")?;
                Ok(PageDropEffect::TopLevel)
            }
            PageItem::Panel(_) | PageItem::Recorder(_) => Ok(PageDropEffect::Direct),
            PageItem::Root => Err("the source cannot be dragged"),
        },
        (PageItem::Filter(from), PageItem::Filter(to)) => {
            if from == to {
                return Err("drop on another filter");
            }
            if !filter_exists(filters, from) || !filter_exists(filters, to) {
                return Err("filter not found");
            }
            if filter_in_branch(filters, from, to) {
                Err("cannot nest inside its own branch")
            } else {
                Ok(PageDropEffect::Nest)
            }
        }
        (PageItem::Filter(_), PageItem::Panel(_)) => Ok(PageDropEffect::AssignFilter),
        (PageItem::Filter(_), PageItem::Recorder(_)) => Ok(PageDropEffect::AssignFilter),
        (PageItem::Panel(_), PageItem::Filter(filter))
        | (PageItem::Recorder(_), PageItem::Filter(filter)) => {
            if filter_exists(filters, filter) {
                Ok(PageDropEffect::AssignFilter)
            } else {
                Err("filter not found")
            }
        }
        (PageItem::Panel(_), PageItem::Panel(_))
        | (PageItem::Panel(_), PageItem::Recorder(_))
        | (PageItem::Recorder(_), PageItem::Panel(_))
        | (PageItem::Recorder(_), PageItem::Recorder(_)) => Err("drop on a filter or the source"),
        (PageItem::Root, _) => Err("the source cannot be dragged"),
    }
}

fn page_item_label(app: &Session, filters: &[NativeFilter], item: &PageItem) -> String {
    match item {
        PageItem::Root => "Simulation / Replay".to_string(),
        PageItem::Filter(id) => format!("Filter \"{}\"", filter_path_name(filters, id)),
        PageItem::Panel(key) => format!(
            "Panel {}",
            super::app::panel_title(
                app,
                PanelRef {
                    kind: key.kind,
                    id: key.id
                }
            )
        ),
        PageItem::Recorder(id) => app
            .snap
            .recorders
            .iter()
            .find(|recorder| recorder.id == *id)
            .map(|recorder| format!("Recorder \"{}\"", recorder.name))
            .unwrap_or_else(|| format!("Recorder {id}")),
    }
}

impl NativeApp {
    fn modal_filters(&self) -> Vec<NativeFilter> {
        match &self.ui.modal {
            Some(Modal::Measurement(state)) => state.filters.clone(),
            _ => self.ui.filters.clone(),
        }
    }

    /// Pushes the effective filter of one assigned branch into a recorder.
    /// Every non-empty filter on the branch applies (AND), and disabling any
    /// ancestor drives the assigned recorder off just like the panel link.
    fn sync_recorder_assignment(
        &mut self,
        recorder: u32,
        filter_id: Option<&str>,
        update_enabled: bool,
    ) {
        let filters = self.modal_filters();
        let Some(filter_id) = filter_id.filter(|id| filter_exists(&filters, id)) else {
            self.ui.recorder_filters.remove(&recorder);
            if recorder == 1 {
                self.session.record_filter_text.clear();
            }
            self.session.send(BusCommand::SetRecorderFilter {
                id: recorder,
                filter: crate::recorder::RecordFilter::default(),
                text: String::new(),
            });
            return;
        };
        let text = filter_branch_text(&filters, filter_id);
        let filter = record_filter_for_chain(&filters, filter_id);
        if recorder == 1 {
            self.session.record_filter_text = text.clone();
        }
        self.session.send(BusCommand::SetRecorderFilter {
            id: recorder,
            filter,
            text,
        });
        if update_enabled {
            self.session.send(BusCommand::SetRecorderEnabled {
                id: recorder,
                enabled: filter_branch_enabled(&filters, filter_id),
            });
        }
    }

    /// Refreshes every recorder assigned to `branch_id` or one of its
    /// descendants after the branch text, nesting or enable state changed.
    fn sync_recorder_branch(&mut self, branch_id: &str, update_enabled: bool) {
        let filters = self.modal_filters();
        let assignments: Vec<(u32, String)> = self
            .ui
            .recorder_filters
            .iter()
            .map(|(recorder, filter)| (*recorder, filter.clone()))
            .collect();
        for (recorder, filter_id) in assignments {
            if !filter_in_branch(&filters, branch_id, &filter_id)
                || !filter_exists(&filters, &filter_id)
            {
                continue;
            }
            self.sync_recorder_assignment(recorder, Some(&filter_id), update_enabled);
        }
    }

    fn set_measure_error(&mut self, message: impl Into<String>) {
        if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
            state.error = message.into();
        }
    }

    pub(super) fn handle_measurement_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        if matches!(ev.key, Key::Esc)
            && let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
            && (state.drag_active || state.drag_source.is_some())
        {
            state.drag_source = None;
            state.drag_start = None;
            state.drag_pointer = None;
            state.drag_active = false;
            state.drag_hover = None;
            let _ = state.tree.handle_key(Key::Esc);
            return;
        }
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
        let pages = matches!(
            &self.ui.modal,
            Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages
        );
        if pages && !matches!(ev.key, Key::Esc) {
            let event = match self.ui.modal.as_mut() {
                Some(Modal::Measurement(state)) => state.tree.handle_key(ev.key),
                _ => None,
            };
            if let Some(TreeEvent::Select { key })
            | Some(TreeEvent::Activate { key })
            | Some(TreeEvent::ContextMenu { key })
            | Some(TreeEvent::Expanded { key })
            | Some(TreeEvent::Collapsed { key }) = event
            {
                self.select_page_key(key);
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
            MeasureInput::PanelName(key) => Some(super::app::panel_title(
                &self.session,
                PanelRef {
                    kind: key.kind,
                    id: key.id,
                },
            )),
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
                    self.set_measure_error("recorder name must not be empty");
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
                    filter: parse_frame_filter_text(&text).filter.to_record_filter(),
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
                    filter.text = trimmed;
                }
                self.sync_recorder_branch(&id, false);
            }
            MeasureInput::PanelName(key) => {
                let trimmed = text.trim().to_string();
                if trimmed.is_empty() {
                    self.set_measure_error("panel name must not be empty");
                    return false;
                }
                let Some(kind) = observer_kind(key.kind) else {
                    self.set_measure_error("this panel has a fixed name");
                    return false;
                };
                if !self.session.rename_observer_window(kind, key.id, &trimmed) {
                    self.set_measure_error("panel not found");
                    return false;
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
        self.refresh_observation_plan();
    }

    pub(super) fn refresh_observation_plan(&mut self) {
        self.ui.observation_plan = compile_observation_plan(&self.session, &self.ui);
    }

    /// Compile/log the current observation plan before a measurement start.
    /// Returns `(errors, warnings)`; issues are also kept in
    /// `ui.observation_plan` for the Measurement Setup window.
    pub(super) fn prepare_observation_plan(&mut self) -> (usize, usize) {
        self.refresh_observation_plan();
        let plan = self.ui.observation_plan.clone();
        log_observation_plan_issues(&mut self.session, &plan)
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
                    state.tab = tab;
                    state.input = None;
                    state.error.clear();
                    state.drag_source = None;
                    state.drag_start = None;
                    state.drag_pointer = None;
                    state.drag_active = false;
                    state.drag_hover = None;
                    state.tree.cancel_drag();
                    if state.selected_recorder.is_none() {
                        state.selected_recorder = self.session.snap.recorders.first().map(|r| r.id);
                    }
                }
            }
            MeasureAction::RecorderSelect(id) => {
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.selected_recorder = Some(id);
                    state.selected_page = Some(PageItem::Recorder(id));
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
                    if let Some(id) = newest {
                        state.selected_page = Some(PageItem::Recorder(id));
                    }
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
                    self.set_measure_error("keep at least one recorder");
                    return;
                }
                self.session.send(BusCommand::RemoveRecorder { id });
                self.ui.recorder_filters.remove(&id);
                let next = self
                    .session
                    .snap
                    .recorders
                    .iter()
                    .find(|recorder| recorder.id != id)
                    .map(|recorder| recorder.id);
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.selected_recorder = next;
                    if matches!(state.selected_page, Some(PageItem::Recorder(selected)) if selected == id)
                    {
                        state.selected_page = next.map(PageItem::Recorder);
                    }
                }
                self.persist_measurement();
            }
            MeasureAction::RecorderFilterMenu(id) => {
                let filters = self.modal_filters();
                let current = self
                    .ui
                    .recorder_filters
                    .get(&id)
                    .cloned()
                    .unwrap_or_default();
                let options = filter_choice_options(&filters, &current, |next| {
                    MeasureAction::RecorderSetFilter(id, next)
                });
                self.open_dropdown(options);
            }
            MeasureAction::RecorderSetFilter(id, next) => {
                let filters = self.modal_filters();
                let expand_key = if next.is_empty() {
                    self.ui.recorder_filters.remove(&id);
                    self.sync_recorder_assignment(id, None, false);
                    None
                } else if filter_exists(&filters, &next) {
                    self.ui.recorder_filters.insert(id, next.clone());
                    self.sync_recorder_assignment(id, Some(&next), true);
                    Some(filter_tree_key(&next))
                } else {
                    self.set_measure_error("filter not found");
                    return;
                };
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    if let Some(key) = expand_key {
                        state.tree.expand(key);
                    }
                    state.selected_recorder = Some(id);
                    state.selected_page = Some(PageItem::Recorder(id));
                    state.error.clear();
                }
                self.persist_measurement();
            }
            MeasureAction::RecorderOpen(id) => {
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.tab = MeasureTab::Recorders;
                    state.selected_recorder = Some(id);
                    state.selected_page = Some(PageItem::Recorder(id));
                    state.input = None;
                    state.error.clear();
                }
            }
            MeasureAction::PageSelect(item) => {
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.selected_page = Some(item.clone());
                    if let PageItem::Recorder(id) = item {
                        state.selected_recorder = Some(id);
                    }
                    state.error.clear();
                }
            }
            MeasureAction::PageDrop(source, target) => match (source, target) {
                (PageItem::Filter(from), PageItem::Root) => {
                    self.execute_measure_action(MeasureAction::FilterSetParent(from, None));
                }
                (PageItem::Panel(key), PageItem::Root) => {
                    self.execute_measure_action(MeasureAction::PanelSetFilter(key, String::new()));
                }
                (PageItem::Recorder(id), PageItem::Root) => {
                    self.execute_measure_action(MeasureAction::RecorderSetFilter(
                        id,
                        String::new(),
                    ));
                }
                (PageItem::Filter(from), PageItem::Filter(to)) if from != to => {
                    self.execute_measure_action(MeasureAction::FilterSetParent(from, Some(to)));
                }
                (PageItem::Filter(filter), PageItem::Panel(key))
                | (PageItem::Panel(key), PageItem::Filter(filter)) => {
                    self.execute_measure_action(MeasureAction::PanelSetFilter(key, filter));
                }
                (PageItem::Filter(filter), PageItem::Recorder(id))
                | (PageItem::Recorder(id), PageItem::Filter(filter)) => {
                    self.execute_measure_action(MeasureAction::RecorderSetFilter(id, filter));
                }
                _ => {}
            },
            MeasureAction::FilterAdd => {
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    let (id, number) = unique_filter_identity(&state.filters);
                    state.filters.push(NativeFilter {
                        id: id.clone(),
                        name: format!("Filter {number}"),
                        text: String::new(),
                        enabled: true,
                        parent: None,
                    });
                    state.selected_page = Some(PageItem::Filter(id));
                    state.error.clear();
                }
                self.persist_measurement();
            }
            MeasureAction::FilterAddChild => {
                let parent = match &self.ui.modal {
                    Some(Modal::Measurement(state)) => match &state.selected_page {
                        Some(PageItem::Filter(id)) if filter_exists(&state.filters, id) => {
                            Some(id.clone())
                        }
                        _ => None,
                    },
                    _ => None,
                };
                let Some(parent) = parent else {
                    self.set_measure_error("select a filter before adding a child");
                    return;
                };
                let parent_key = filter_tree_key(&parent);
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    let (id, number) = unique_filter_identity(&state.filters);
                    state.filters.push(NativeFilter {
                        id: id.clone(),
                        name: format!("Filter {number}"),
                        text: String::new(),
                        enabled: true,
                        parent: Some(parent),
                    });
                    state.tree.expand(parent_key);
                    state.selected_page = Some(PageItem::Filter(id));
                    state.error.clear();
                }
                self.persist_measurement();
            }
            MeasureAction::FilterToggle(id) => {
                let mut found = false;
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
                    && let Some(filter) = state.filters.iter_mut().find(|filter| filter.id == id)
                {
                    filter.enabled = !filter.enabled;
                    state.error.clear();
                    found = true;
                }
                if found {
                    self.sync_recorder_branch(&id, true);
                }
                self.persist_measurement();
            }
            MeasureAction::FilterSetParent(id, parent) => {
                let filters = self.modal_filters();
                if !filter_exists(&filters, &id) {
                    self.set_measure_error("filter not found");
                    return;
                }
                if let Some(parent) = &parent {
                    if !filter_exists(&filters, parent) {
                        self.set_measure_error("parent filter not found");
                        return;
                    }
                    if filter_in_branch(&filters, &id, parent) {
                        self.set_measure_error("cannot nest a filter inside its own branch");
                        return;
                    }
                }
                let expand_key = parent.as_deref().map(filter_tree_key);
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
                    && let Some(filter) = state.filters.iter_mut().find(|filter| filter.id == id)
                {
                    filter.parent = parent;
                    if let Some(key) = expand_key {
                        state.tree.expand(key);
                    }
                    state.error.clear();
                }
                self.sync_recorder_branch(&id, true);
                self.persist_measurement();
            }
            MeasureAction::FilterParentMenu(id) => {
                let filters = self.modal_filters();
                let current_parent = filters
                    .iter()
                    .find(|filter| filter.id == id)
                    .and_then(|filter| filter.parent.clone());
                let mut options = vec![(
                    "none (top level)".to_string(),
                    current_parent.is_none(),
                    MenuAction::MeasureCmd(MeasureAction::FilterSetParent(id.clone(), None)),
                )];
                for (candidate, _) in filter_tree_order(&filters) {
                    if filter_in_branch(&filters, &id, &candidate) {
                        continue;
                    }
                    let name = filter_path_name(&filters, &candidate);
                    let label = if filter_branch_enabled(&filters, &candidate) {
                        name
                    } else {
                        format!("{name} (off)")
                    };
                    let active = current_parent.as_deref() == Some(candidate.as_str());
                    options.push((
                        label,
                        active,
                        MenuAction::MeasureCmd(MeasureAction::FilterSetParent(
                            id.clone(),
                            Some(candidate),
                        )),
                    ));
                }
                self.open_dropdown(options);
            }
            MeasureAction::FilterDelete(id) => {
                let old_filters = self.modal_filters();
                let Some(target) = old_filters.iter().find(|filter| filter.id == id).cloned()
                else {
                    return;
                };
                let parent = target.parent.clone();
                let affected_recorders: Vec<u32> = self
                    .ui
                    .recorder_filters
                    .iter()
                    .filter(|(_, filter_id)| filter_in_branch(&old_filters, &id, filter_id))
                    .map(|(recorder, _)| *recorder)
                    .collect();
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.filters.retain(|filter| filter.id != id);
                    for filter in &mut state.filters {
                        if filter.parent.as_deref() == Some(id.as_str()) {
                            filter.parent = parent.clone();
                        }
                    }
                    if matches!(&state.selected_page, Some(PageItem::Filter(selected)) if selected == &id)
                    {
                        state.selected_page = parent
                            .clone()
                            .filter(|parent| filter_exists(&state.filters, parent))
                            .map(PageItem::Filter)
                            .or_else(|| {
                                state
                                    .filters
                                    .first()
                                    .map(|filter| PageItem::Filter(filter.id.clone()))
                            });
                    }
                    state.error.clear();
                }
                let old_windows = std::mem::take(&mut self.ui.window_filters);
                for (key, filter_id) in old_windows {
                    if filter_id == id {
                        if let Some(parent) = &parent {
                            self.ui.window_filters.insert(key, parent.clone());
                        }
                    } else {
                        self.ui.window_filters.insert(key, filter_id);
                    }
                }
                let old_recorders = std::mem::take(&mut self.ui.recorder_filters);
                for (recorder, filter_id) in old_recorders {
                    if filter_id == id {
                        if let Some(parent) = &parent {
                            self.ui.recorder_filters.insert(recorder, parent.clone());
                        }
                    } else {
                        self.ui.recorder_filters.insert(recorder, filter_id);
                    }
                }
                for recorder in affected_recorders {
                    let next = self.ui.recorder_filters.get(&recorder).cloned();
                    match next {
                        Some(filter_id) => {
                            self.sync_recorder_assignment(recorder, Some(&filter_id), true)
                        }
                        None => self.sync_recorder_assignment(recorder, None, false),
                    }
                }
                self.persist_measurement();
            }
            MeasureAction::PanelAdd(kind) => {
                if !kind.is_multi() {
                    return;
                }
                let id = super::app::create_window(&mut self.session, kind);
                let key = PanelKey { kind, id };
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.selected_page = Some(PageItem::Panel(key));
                    state.error.clear();
                }
                self.persist_measurement();
            }
            MeasureAction::PanelFilterMenu(key) => {
                let filters = self.modal_filters();
                let current = self
                    .ui
                    .window_filters
                    .get(&key)
                    .cloned()
                    .unwrap_or_default();
                let options = filter_choice_options(&filters, &current, |next| {
                    MeasureAction::PanelSetFilter(key, next)
                });
                self.open_dropdown(options);
            }
            MeasureAction::PanelSetFilter(key, next) => {
                let filters = self.modal_filters();
                let expand_key = if next.is_empty() {
                    self.ui.window_filters.remove(&key);
                    None
                } else if filter_exists(&filters, &next) {
                    let expand_key = filter_tree_key(&next);
                    self.ui.window_filters.insert(key, next);
                    Some(expand_key)
                } else {
                    self.set_measure_error("filter not found");
                    return;
                };
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    if let Some(expand_key) = expand_key {
                        state.tree.expand(expand_key);
                    }
                    state.selected_page = Some(PageItem::Panel(key));
                    state.error.clear();
                }
                self.persist_measurement();
            }
            MeasureAction::PanelToggleDisconnect(key) => {
                if !self.ui.window_disconnected.remove(&key) {
                    self.ui.window_disconnected.insert(key);
                }
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.selected_page = Some(PageItem::Panel(key));
                    state.error.clear();
                }
                self.persist_measurement();
            }
            MeasureAction::PanelSlotMenu(key) => {
                let layout = self.ui.layout;
                let slots = self.ui.slots[layout.index()];
                let current = slots
                    .iter()
                    .take(layout.slot_count())
                    .position(|pref| pref.kind == key.kind && pref.id == key.id);
                let mut options = Vec::new();
                for (slot, label) in layout.slot_labels().iter().enumerate() {
                    options.push((
                        format!("{} ({label})", label),
                        current == Some(slot),
                        MenuAction::MeasureCmd(MeasureAction::PanelSetSlot(key, slot)),
                    ));
                }
                self.open_dropdown(options);
            }
            MeasureAction::PanelSetSlot(key, slot) => {
                let layout = self.ui.layout;
                if slot >= layout.slot_count() {
                    return;
                }
                if !panel_exists(&self.session, key) {
                    self.set_measure_error("panel not found");
                    return;
                }
                let pref = PanelRef {
                    kind: key.kind,
                    id: key.id,
                };
                let slots = &mut self.ui.slots[layout.index()];
                if let Some(other) = slots
                    .iter()
                    .take(layout.slot_count())
                    .position(|existing| existing.kind == pref.kind && existing.id == pref.id)
                {
                    if other != slot {
                        slots.swap(slot, other);
                    }
                } else {
                    slots[slot] = pref;
                }
                self.ui.maximized_slot = None;
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.selected_page = Some(PageItem::Panel(key));
                    state.error.clear();
                }
            }
            MeasureAction::PanelDelete(key) => {
                let Some(kind) = observer_kind(key.kind) else {
                    return;
                };
                let instances = super::app::panel_instances(&self.session, key.kind);
                if !instances.iter().any(|(id, _)| *id == key.id) {
                    self.set_measure_error("panel not found");
                    return;
                }
                if instances.len() <= 1 {
                    self.set_measure_error(format!("keep at least one {} panel", key.kind.label()));
                    return;
                }
                if let Err(error) = self.session.remove_observer_window(kind, key.id) {
                    self.set_measure_error(error);
                    return;
                }
                self.ui.tables.remove(&key);
                self.ui.table_areas.remove(&key);
                self.ui.scrolls.remove(&key);
                self.ui.auto_follow.remove(&key);
                self.ui.queries.remove(&key);
                self.ui.trace_cache.remove(&key);
                self.ui.panel_filters.remove(&key);
                self.ui.chart_areas.remove(&key);
                if self
                    .ui
                    .chart_drag
                    .as_ref()
                    .is_some_and(|drag| drag.window_id == key.id)
                {
                    self.ui.chart_drag = None;
                }
                if self.ui.focused_table == Some(key) {
                    self.ui.focused_table = None;
                }
                if self.ui.active_table == Some(key) {
                    self.ui.active_table = None;
                }
                self.ui.window_filters.remove(&key);
                self.ui.window_disconnected.remove(&key);
                if key.kind == PanelKind::Graphic {
                    self.ui.chart_views.remove(&key.id);
                }
                if self
                    .ui
                    .active_input
                    .as_ref()
                    .is_some_and(|(active, _)| *active == key)
                {
                    self.ui.active_input = None;
                }
                for layout in super::app::LayoutId::ALL {
                    let slots = self.ui.slots[layout.index()];
                    let mut replacements = Vec::new();
                    for slot in 0..layout.slot_count() {
                        if slots[slot].kind == key.kind && slots[slot].id == key.id {
                            replacements.push((
                                slot,
                                slot_replacement(&self.session, layout, &slots, slot, key),
                            ));
                        }
                    }
                    for (slot, pref) in replacements {
                        self.ui.slots[layout.index()][slot] = pref;
                    }
                }
                self.ui.maximized_slot = None;
                let next = super::app::panel_instances(&self.session, key.kind)
                    .first()
                    .map(|(id, _)| {
                        PageItem::Panel(PanelKey {
                            kind: key.kind,
                            id: *id,
                        })
                    });
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    if matches!(&state.selected_page, Some(PageItem::Panel(selected)) if *selected == key)
                    {
                        state.selected_page = next;
                    }
                    state.error.clear();
                }
                self.persist_measurement();
            }
            MeasureAction::Close | MeasureAction::StartInput(_) | MeasureAction::CancelInput => {}
        }
    }

    fn open_page_context_menu(&mut self, item: PageItem) {
        let mut items: Vec<MenuItem> = Vec::new();
        let mut actions: Vec<Option<MenuAction>> = Vec::new();
        let mut push = |item: MenuItem, action: Option<MenuAction>| {
            items.push(item);
            actions.push(action);
        };
        match item {
            PageItem::Root => return,
            PageItem::Filter(id) => {
                let filters = self.modal_filters();
                let filter = filters.iter().find(|filter| filter.id == id).cloned();
                let Some(filter) = filter else {
                    return;
                };
                push(
                    MenuItem::action(if filter.enabled {
                        "Disable filter"
                    } else {
                        "Enable filter"
                    }),
                    Some(MenuAction::MeasureCmd(MeasureAction::FilterToggle(
                        id.clone(),
                    ))),
                );
                push(
                    MenuItem::action("New child filter"),
                    Some(MenuAction::MeasureCmd(MeasureAction::FilterAddChild)),
                );
                if filter.parent.is_some() {
                    push(
                        MenuItem::action("Move to top level"),
                        Some(MenuAction::MeasureCmd(MeasureAction::FilterSetParent(
                            id.clone(),
                            None,
                        ))),
                    );
                }
                push(
                    MenuItem::action("Rename"),
                    Some(MenuAction::MeasureCmd(MeasureAction::StartInput(
                        MeasureInput::FilterName(id.clone()),
                    ))),
                );
                push(MenuItem::separator(), None);
                push(
                    MenuItem::action("Delete filter"),
                    Some(MenuAction::MeasureCmd(MeasureAction::FilterDelete(id))),
                );
            }
            PageItem::Panel(key) => {
                let disconnected = self.ui.window_disconnected.contains(&key);
                push(
                    MenuItem::action(if disconnected {
                        "Reconnect"
                    } else {
                        "Disconnect"
                    }),
                    Some(MenuAction::MeasureCmd(
                        MeasureAction::PanelToggleDisconnect(key),
                    )),
                );
                if key.kind.is_multi() {
                    push(
                        MenuItem::action("Rename"),
                        Some(MenuAction::MeasureCmd(MeasureAction::StartInput(
                            MeasureInput::PanelName(key),
                        ))),
                    );
                    push(
                        MenuItem::action("Delete instance"),
                        Some(MenuAction::MeasureCmd(MeasureAction::PanelDelete(key))),
                    );
                }
            }
            PageItem::Recorder(id) => {
                let recorder = self
                    .session
                    .snap
                    .recorders
                    .iter()
                    .find(|recorder| recorder.id == id);
                let Some(recorder) = recorder else {
                    return;
                };
                push(
                    MenuItem::action(if recorder.enabled {
                        "Disconnect"
                    } else {
                        "Connect"
                    }),
                    Some(MenuAction::MeasureCmd(MeasureAction::RecorderEnable(
                        id,
                        !recorder.enabled,
                    ))),
                );
                push(
                    MenuItem::action("Open in Recorders tab"),
                    Some(MenuAction::MeasureCmd(MeasureAction::RecorderOpen(id))),
                );
            }
        }
        if items.is_empty() {
            return;
        }
        let anchor = self
            .ui
            .last_hit_rect
            .unwrap_or_else(|| Rect::new(1, 1, 1, 1));
        let width = self.ui.view_width;
        let height = self.ui.view_height;
        self.open_menu_at_size(width, height, anchor, items, actions);
    }

    fn select_page_key(&mut self, key: TreeKey) {
        let filters = self.modal_filters();
        if let Some(item) = page_item_from_key(key, &filters) {
            self.execute_measure_action(MeasureAction::PageSelect(item));
        }
    }

    fn tree_pointer_down(&mut self, list: Rect, m: MouseEvent) {
        let event = match self.ui.modal.as_mut() {
            Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages => {
                state.tree.handle_mouse(list, m)
            }
            _ => None,
        };
        match event {
            Some(TreeEvent::Select { key }) => {
                self.select_page_key(key);
                let filters = self.modal_filters();
                let Some(item) = page_item_from_key(key, &filters) else {
                    return;
                };
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.drag_hover = None;
                    state.drag_active = false;
                    if item == PageItem::Root {
                        state.drag_source = None;
                        state.drag_start = None;
                        state.drag_pointer = None;
                    } else {
                        state.drag_source = Some(item);
                        state.drag_start = Some((m.x, m.y));
                        state.drag_pointer = Some((m.x, m.y));
                        state.tree.begin_drag(key);
                    }
                }
            }
            Some(TreeEvent::Activate { key })
            | Some(TreeEvent::Expanded { key })
            | Some(TreeEvent::Collapsed { key }) => {
                self.select_page_key(key);
                if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                    state.drag_source = None;
                    state.drag_start = None;
                    state.drag_pointer = None;
                    state.drag_active = false;
                    state.drag_hover = None;
                }
            }
            Some(TreeEvent::ContextMenu { key }) => {
                self.select_page_key(key);
                let filters = self.modal_filters();
                if let Some(item) = page_item_from_key(key, &filters) {
                    self.open_page_context_menu(item);
                }
            }
            _ => {}
        }
    }

    fn tree_pointer_right(&mut self, list: Rect, m: MouseEvent) {
        let event = match self.ui.modal.as_mut() {
            Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages => {
                state.tree.handle_mouse(list, m)
            }
            _ => None,
        };
        if let Some(TreeEvent::ContextMenu { key }) = event {
            self.select_page_key(key);
            let filters = self.modal_filters();
            if let Some(item) = page_item_from_key(key, &filters) {
                self.open_page_context_menu(item);
            }
        }
    }

    fn tree_update_drag_hover(&mut self, list: Rect, x: u16, y: u16) {
        if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
            if state.tab != MeasureTab::Pages || state.drag_source.is_none() {
                return;
            }
            state.drag_pointer = Some((x, y));
            let source_key = state.drag_source.as_ref().map(page_item_key);
            let target_key = state.tree.update_drag(list, x, y);
            if target_key.is_some() && target_key == source_key {
                let _ = state.tree.end_drag();
                if let Some(key) = source_key {
                    state.tree.begin_drag(key);
                }
                state.drag_hover = None;
            } else if let Some(key) = target_key {
                let target = page_item_from_key(key, &state.filters);
                if let (Some(source), Some(target)) = (state.drag_source.as_ref(), target.as_ref())
                {
                    let valid = page_drop_effect(source, target, &state.filters).is_ok();
                    state.tree.set_drag_valid(valid);
                    state.drag_hover = Some(target.clone());
                } else {
                    state.drag_hover = None;
                }
            } else {
                state.drag_hover = None;
            }
        }
    }

    fn tree_pointer_drag(&mut self, list: Rect, m: MouseEvent) {
        let scrollbar = matches!(
            &self.ui.modal,
            Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages
                && state.tree.is_scrollbar_dragging()
        );
        if scrollbar {
            if let Some(Modal::Measurement(state)) = self.ui.modal.as_mut() {
                state.tree.handle_mouse(list, m);
            }
            return;
        }
        let started = match self.ui.modal.as_mut() {
            Some(Modal::Measurement(state)) => {
                if state.tab != MeasureTab::Pages || state.drag_source.is_none() {
                    return;
                }
                let Some((sx, sy)) = state.drag_start else {
                    return;
                };
                if m.x == sx && m.y == sy {
                    return;
                }
                state.drag_active = true;
                state.drag_pointer = Some((m.x, m.y));
                true
            }
            _ => false,
        };
        if started {
            self.tree_update_drag_hover(list, m.x, m.y);
        }
    }

    pub(super) fn measurement_drag_scroll_tick(&mut self) {
        let Some(list) = self.ui.modal_list else {
            return;
        };
        let ticks = self.ui.ticks;
        let pointer = match self.ui.modal.as_mut() {
            Some(Modal::Measurement(state))
                if state.tab == MeasureTab::Pages
                    && state.drag_active
                    && ticks >= state.last_drag_scroll_tick.saturating_add(3) =>
            {
                let Some(pointer) = state.drag_pointer else {
                    return;
                };
                state.last_drag_scroll_tick = ticks;
                Some(pointer)
            }
            _ => None,
        };
        if let Some((x, y)) = pointer {
            self.tree_update_drag_hover(list, x, y);
        }
    }

    fn tree_pointer_up(&mut self, m: MouseEvent) {
        let _ = m;
        let (source, active, target_key) = match self.ui.modal.as_mut() {
            Some(Modal::Measurement(state)) => {
                let source = state.drag_source.clone();
                let active = state.drag_active;
                let target_key = if active {
                    state.tree.end_drag().and_then(|drop| drop.target)
                } else {
                    state.tree.cancel_drag();
                    None
                };
                state.drag_source = None;
                state.drag_start = None;
                state.drag_pointer = None;
                state.drag_active = false;
                state.drag_hover = None;
                (source, active, target_key)
            }
            _ => (None, false, None),
        };
        if !active {
            return;
        }
        let (Some(source), Some(target_key)) = (source, target_key) else {
            return;
        };
        let filters = self.modal_filters();
        let Some(target) = page_item_from_key(target_key, &filters) else {
            return;
        };
        if target == source {
            return;
        }
        match page_drop_effect(&source, &target, &filters) {
            Ok(_) => {
                self.execute_measure_action(MeasureAction::PageDrop(source, target));
            }
            Err(reason) => {
                self.set_measure_error(reason);
            }
        }
    }

    pub(super) fn handle_measurement_mouse(&mut self, m: MouseEvent) {
        let list = self.ui.modal_list;
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
            if let Some(list) = list
                && list.contains(m.x, m.y)
                && let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
            {
                match state.tab {
                    MeasureTab::Pages => {
                        state.tree.handle_wheel(m);
                    }
                    MeasureTab::Recorders => {
                        state.list_scroll.handle_mouse(list, m);
                    }
                }
            }
            return;
        }
        match m.kind {
            MouseKind::Down(MouseButton::Left) => {
                let hit = self.take_modal_hit(m);
                match hit {
                    Some(Hit::Measure(action)) => self.execute_measure_action(action),
                    None => {
                        let in_pages_tree = list.is_some_and(|rect| rect.contains(m.x, m.y))
                            && matches!(
                                &self.ui.modal,
                                Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages
                            );
                        if let (true, Some(list)) = (in_pages_tree, list) {
                            self.tree_pointer_down(list, m);
                        } else {
                            let _ = self.commit_measure_input();
                        }
                    }
                    _ => {}
                }
            }
            MouseKind::Down(MouseButton::Right) => {
                if list.is_some_and(|rect| rect.contains(m.x, m.y))
                    && matches!(
                        &self.ui.modal,
                        Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages
                    )
                    && let Some(list) = list
                {
                    self.tree_pointer_right(list, m);
                }
            }
            MouseKind::Drag(MouseButton::Left) => {
                let scrolling = matches!(
                    &self.ui.modal,
                    Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages
                        && state.tree.is_scrollbar_dragging()
                );
                if let Some(list) = list
                    && (scrolling
                        || matches!(
                            &self.ui.modal,
                            Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages
                                && (state.drag_active || state.drag_source.is_some())
                        ))
                {
                    self.tree_pointer_drag(list, m);
                }
            }
            MouseKind::Up(MouseButton::Left) => {
                let scrollbar = matches!(
                    &self.ui.modal,
                    Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages
                        && state.tree.is_scrollbar_dragging()
                );
                if scrollbar {
                    if let Some(list) = list
                        && let Some(Modal::Measurement(state)) = self.ui.modal.as_mut()
                    {
                        state.tree.handle_mouse(list, m);
                    }
                    return;
                }
                if matches!(
                    &self.ui.modal,
                    Some(Modal::Measurement(state)) if state.tab == MeasureTab::Pages
                        && (state.drag_active || state.drag_source.is_some())
                ) {
                    self.tree_pointer_up(m);
                }
            }
            _ => {}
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
    if enabled {
        hits.push((rect, Hit::Measure(action)));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_m_auto_button(
    hits: &mut Vec<(Rect, Hit)>,
    view: &mut View<'_>,
    x: &mut u16,
    right: u16,
    y: u16,
    label: &str,
    style: Style,
    action: MeasureAction,
    enabled: bool,
) {
    let w = text_width(label) as u16 + 2;
    if *x + w > right {
        return;
    }
    draw_m_button(
        hits,
        view,
        Rect::new(*x, y, w, 1),
        label,
        style,
        action,
        enabled,
    );
    *x += w + 1;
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
    let plan = ui.observation_plan.clone();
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
                    &recorder_filter_map,
                    &window_filters,
                    &window_disconnected,
                    &plan,
                    view,
                    body,
                    p,
                    ticks,
                    &mut hits,
                    &mut list_rect_out,
                    &mut detail_rect_out,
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
        } else if state.tab == MeasureTab::Pages && plan.has_issues() {
            let style = if plan.errors() > 0 {
                error_style
            } else {
                Style::new().fg(p.warning).bold()
            };
            let first = plan
                .issues
                .first()
                .map(|issue| issue.text())
                .unwrap_or_default();
            view.print(
                rect.x + 2,
                rect.bottom().saturating_sub(1),
                &TableState::clip_text(
                    &format!(" plan: {} · {first}", plan_summary(&plan)),
                    rect.w.saturating_sub(4),
                ),
                style,
            );
        } else {
            let hint = if state.tab == MeasureTab::Recorders {
                "Each recorder has its own filter and file; Start/Stop and Connect/Disconnect apply only to it."
            } else if state.drag_active {
                "Drop on the outlined row · drop on Simulation / Replay to detach / top level · Esc cancels drag"
            } else {
                "Drag filters onto filters to nest; drag panels or recorders onto filters to assign, or onto Simulation / Replay to detach."
            };
            view.print(
                rect.x + 2,
                rect.bottom().saturating_sub(1),
                &TableState::clip_text(hint, rect.w.saturating_sub(4)),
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
        .map(|id| filter_assignment_name(&state.filters, id))
        .unwrap_or_else(|| "none".to_string());
    let filter_label = format!(
        "Filter: {} ▾",
        TableState::clip_text(&assigned, detail.w.saturating_sub(22))
    );
    let fw = (text_width(&filter_label) + 1).min(detail.w.saturating_sub(14));
    draw_m_button(
        hits,
        view,
        Rect::new(detail.x + 13, y, fw, 1),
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
    let diagnostics = format!(
        "Written: {} · Filtered: {} · Errors: {}{}",
        recorder.frames_written,
        recorder.frames_filtered,
        recorder.write_errors,
        if recorder.last_error.is_empty() {
            String::new()
        } else {
            format!(" · {}", recorder.last_error)
        }
    );
    view.print(
        detail.x,
        y,
        &TableState::clip_text(&diagnostics, detail.w),
        if recorder.write_errors > 0 {
            Style::new().fg(p.warning).bold()
        } else {
            st(p.dim)
        },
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RightKind {
    Muted,
    Dim,
    Warning,
}

#[derive(Clone)]
enum PageRowKind {
    Root,
    Filter { id: String, enabled: bool },
    Panel,
    Recorder,
}

#[derive(Clone)]
struct PageVisual {
    kind: PageRowKind,
    label: String,
    right: String,
    right_kind: RightKind,
}

#[allow(clippy::too_many_arguments)]
fn draw_pages_tab(
    app: &Session,
    state: &mut MeasurementModal,
    layout: super::app::LayoutId,
    layout_slots: &[PanelRef; 4],
    recorder_filter_map: &std::collections::HashMap<u32, String>,
    window_filters: &std::collections::HashMap<PanelKey, String>,
    window_disconnected: &std::collections::HashSet<PanelKey>,
    plan: &ObservationPlan,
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
    let bold = Style::new().fg(p.strong).bold();
    let danger = Style::new().fg(p.error).bg(p.button);
    let selected_filter = match &state.selected_page {
        Some(PageItem::Filter(id)) if filter_exists(&state.filters, id) => Some(id.clone()),
        _ => None,
    };
    let mut x = body.x;
    draw_m_auto_button(
        hits,
        view,
        &mut x,
        body.right(),
        body.y,
        "+ Filter",
        primary,
        MeasureAction::FilterAdd,
        true,
    );
    draw_m_auto_button(
        hits,
        view,
        &mut x,
        body.right(),
        body.y,
        "+ Child",
        btn,
        MeasureAction::FilterAddChild,
        selected_filter.is_some(),
    );
    if state.drag_active
        && let Some(source) = state.drag_source.clone()
    {
        let source_label = page_item_label(app, &state.filters, &source);
        let mut banner_error = false;
        let (banner, banner_style) = match state.drag_hover.clone() {
            Some(target) => match page_drop_effect(&source, &target, &state.filters) {
                Ok(effect) => {
                    let target_label = page_item_label(app, &state.filters, &target);
                    (
                        format!(
                            " DRAG  {source_label}  →  {} {target_label} ",
                            effect.verb()
                        ),
                        Style::new().fg(p.background).bg(p.accent).bold(),
                    )
                }
                Err(reason) => {
                    banner_error = true;
                    (
                        format!(" DRAG  {source_label}  ✗  {reason} "),
                        Style::new().fg(p.background).bg(p.error).bold(),
                    )
                }
            },
            None => (
                format!(
                    " DRAG  {source_label}  →  drop on a filter, panel/recorder, or Simulation / Replay "
                ),
                Style::new().fg(p.background).bg(p.accent).bold(),
            ),
        };
        let banner_x = x + 1;
        let banner_w = body.right().saturating_sub(banner_x);
        if banner_w > 0 {
            let bg = if banner_error { p.error } else { p.accent };
            view.fill_bg(Rect::new(banner_x, body.y, banner_w, 1), bg);
            view.print(
                banner_x,
                body.y,
                &TableState::clip_text(&banner, banner_w),
                banner_style,
            );
        }
    } else if x + 2 < body.right() {
        view.print(
            x + 1,
            body.y,
            &TableState::clip_text(
                "Select a row; drag rows onto a filter to assign or nest",
                body.right().saturating_sub(x + 2),
            ),
            st(p.muted),
        );
    }
    if body.y + 1 < body.bottom() {
        let mut x = body.x;
        if x + 11 <= body.right() {
            view.print(x, body.y + 1, "New panel:", st(p.muted));
            x += 11;
        }
        for kind in [
            PanelKind::Trace,
            PanelKind::Messages,
            PanelKind::Graphic,
            PanelKind::Values,
            PanelKind::State,
        ] {
            let label = format!("+ {}", kind.label());
            draw_m_auto_button(
                hits,
                view,
                &mut x,
                body.right(),
                body.y + 1,
                &label,
                btn,
                MeasureAction::PanelAdd(kind),
                true,
            );
        }
    }
    if body.h > 5 {
        view.hline(
            body.x,
            body.y + 2,
            body.w.saturating_sub(1),
            Line::thin(p.border_soft),
        );
    }
    let pane_y = body.y.saturating_add(3);
    let pane_h = body.bottom().saturating_sub(pane_y);
    if pane_h == 0 || body.w < 24 {
        return;
    }
    let list_w = ((body.w as u32 * 46 / 100) as u16).clamp(24, 56);
    let list = Rect::new(body.x, pane_y, list_w, pane_h);
    let divider_x = list.right();
    let detail = Rect::new(
        divider_x + 2,
        pane_y,
        body.right().saturating_sub(divider_x + 2),
        pane_h,
    );
    *list_rect_out = Some(list);
    *detail_rect_out = Some(detail);
    view.fill_bg(list, p.table_row);
    view.vline(divider_x, pane_y, pane_h, Line::thin(p.border_soft));

    // Build the generic canvat tree: Simulation / Replay is the root, filters
    // and modules are its descendants, and expansion/scroll/drag state lives
    // in TreeState.
    let mut nodes = Vec::new();
    let mut visuals: std::collections::HashMap<TreeKey, PageVisual> =
        std::collections::HashMap::new();
    nodes.push(TreeNode::new(TREE_ROOT_KEY).has_children(true));
    let mut filter_keys = Vec::new();
    for filter in &state.filters {
        let key = filter_tree_key(&filter.id);
        filter_keys.push(key);
        let parent = filter
            .parent
            .as_deref()
            .filter(|parent| filter_exists(&state.filters, parent))
            .map(filter_tree_key)
            .unwrap_or(TREE_ROOT_KEY);
        nodes.push(TreeNode::new(key).parent(Some(parent)));
        let label = if filter.text.trim().is_empty() {
            format!("{}  (all)", filter.name)
        } else {
            format!("{}  {}", filter.name, filter.text)
        };
        let branch_on = filter_branch_enabled(&state.filters, &filter.id);
        visuals.insert(
            key,
            PageVisual {
                kind: PageRowKind::Filter {
                    id: filter.id.clone(),
                    enabled: filter.enabled,
                },
                label,
                right: if branch_on {
                    String::new()
                } else {
                    "off".to_string()
                },
                right_kind: RightKind::Warning,
            },
        );
    }
    let mut module_count = 0usize;
    for kind in PanelKind::ALL {
        for (id, title) in super::app::panel_instances(app, kind) {
            let key = PanelKey { kind, id };
            module_count += 1;
            let assigned = window_filters
                .get(&key)
                .filter(|filter_id| filter_exists(&state.filters, filter_id))
                .map(|filter_id| filter_tree_key(filter_id))
                .unwrap_or(TREE_ROOT_KEY);
            let tree_key = panel_tree_key(key);
            nodes.push(TreeNode::new(tree_key).parent(Some(assigned)));
            let slot = layout_slots
                .iter()
                .take(layout.slot_count())
                .position(|pref| pref.kind == kind && pref.id == id)
                .map(|slot| layout.slot_labels()[slot]);
            let branch_off = window_filters
                .get(&key)
                .is_some_and(|filter_id| !filter_branch_enabled(&state.filters, filter_id));
            let disconnected = window_disconnected.contains(&key) || branch_off;
            let (right, right_kind) = if disconnected {
                ("off".to_string(), RightKind::Warning)
            } else if let Some(slot) = slot {
                (slot.to_string(), RightKind::Muted)
            } else {
                ("hidden".to_string(), RightKind::Dim)
            };
            visuals.insert(
                tree_key,
                PageVisual {
                    kind: PageRowKind::Panel,
                    label: title,
                    right,
                    right_kind,
                },
            );
        }
    }
    for recorder in &app.snap.recorders {
        module_count += 1;
        let assigned = recorder_filter_map
            .get(&recorder.id)
            .filter(|filter_id| filter_exists(&state.filters, filter_id))
            .map(|filter_id| filter_tree_key(filter_id))
            .unwrap_or(TREE_ROOT_KEY);
        let tree_key = recorder_tree_key(recorder.id);
        nodes.push(TreeNode::new(tree_key).parent(Some(assigned)));
        visuals.insert(
            tree_key,
            PageVisual {
                kind: PageRowKind::Recorder,
                label: recorder.name.clone(),
                right: if recorder.enabled {
                    "on".to_string()
                } else {
                    "off".to_string()
                },
                right_kind: if recorder.enabled {
                    RightKind::Muted
                } else {
                    RightKind::Warning
                },
            },
        );
    }
    visuals.insert(
        TREE_ROOT_KEY,
        PageVisual {
            kind: PageRowKind::Root,
            label: "Simulation / Replay".to_string(),
            right: format!("{}f · {}m", state.filters.len(), module_count),
            right_kind: RightKind::Muted,
        },
    );
    state.tree.set_nodes(nodes);
    for key in std::iter::once(TREE_ROOT_KEY).chain(filter_keys.iter().copied()) {
        if state.tree.has_children(key) && state.seen_tree_keys.insert(key) {
            state.tree.expand(key);
        }
    }
    let selected_key = state.selected_page.as_ref().map(page_item_key);
    if let Some(key) = selected_key
        && state.tree.row_index(key).is_some()
    {
        state.tree.select_key(key);
    } else {
        let fallback = state
            .tree
            .selected_key()
            .filter(|key| state.tree.row_index(*key).is_some())
            .or_else(|| {
                state
                    .tree
                    .rows()
                    .iter()
                    .find(|row| !row.is_root())
                    .map(|row| row.key)
            })
            .or_else(|| state.tree.rows().first().map(|row| row.key));
        if let Some(key) = fallback {
            state.tree.select_key(key);
            if let Some(item) = page_item_from_key(key, &state.filters) {
                state.selected_page = Some(item);
            }
        } else {
            state.selected_page = None;
        }
    }
    let mut tstyle = super::theme::tree_style();
    tstyle.row_alt_style = tstyle.row_style;
    let tree_layout = state.tree.layout(list);
    state.tree.render(view, &tree_layout, &tstyle);
    let row_layouts = state.tree.visible_row_layouts(&tree_layout);
    let drag_active = state.drag_active;
    let drag_source = state.drag_source.clone();
    let target_badge = Style::new().fg(p.background).bg(p.accent).bold();
    let blocked_badge = Style::new().fg(p.background).bg(p.error).bold();
    for row_layout in row_layouts {
        let Some(visual) = visuals.get(&row_layout.key) else {
            continue;
        };
        let item_key = row_layout.key;
        let row_style = state.tree.row_style_for(row_layout.index, &tstyle);
        let is_drop_target = state.tree.drag_target() == Some(item_key);
        let drop_valid = state.tree.drag_valid();
        let selected = state.tree.is_selected(item_key);
        let is_source = drag_active && drag_source.as_ref().map(page_item_key) == Some(item_key);
        let item = page_item_from_key(item_key, &state.filters);
        let drop_effect = if drag_active && !is_source {
            match (&drag_source, item.as_ref()) {
                (Some(source), Some(target)) => {
                    page_drop_effect(source, target, &state.filters).ok()
                }
                _ => None,
            }
        } else {
            None
        };
        let candidate = drag_active && !is_source && !is_drop_target && drop_effect.is_some();
        let mut text_style = row_style;
        if !is_drop_target && selected {
            text_style = text_style.bold();
        }
        if is_source || candidate {
            text_style = text_style.fg(p.accent).bold();
        } else if drag_active && !is_drop_target {
            text_style = text_style.fg(p.dim);
        } else if matches!(visual.kind, PageRowKind::Root) && !selected && !is_drop_target {
            text_style = text_style.fg(p.accent).bold();
        }
        let (right_text, right_style) = if is_source {
            ("drag".to_string(), text_style.fg(p.accent).bold())
        } else if is_drop_target {
            if drop_valid {
                (
                    drop_effect
                        .map(PageDropEffect::short)
                        .unwrap_or("drop")
                        .to_string(),
                    target_badge,
                )
            } else {
                ("blocked".to_string(), blocked_badge)
            }
        } else if candidate {
            (
                drop_effect
                    .map(PageDropEffect::short)
                    .unwrap_or("drop")
                    .to_string(),
                text_style.fg(p.accent).bold(),
            )
        } else if drag_active {
            (visual.right.clone(), text_style.fg(p.dim))
        } else {
            let style = match visual.right_kind {
                RightKind::Muted => text_style.fg(p.muted),
                RightKind::Dim => text_style.fg(p.dim),
                RightKind::Warning => text_style.fg(p.warning).bold(),
            };
            (visual.right.clone(), style)
        };
        let content = row_layout.content_rect;
        let inner_right = content.right();
        if content.is_empty() || inner_right == 0 {
            continue;
        }
        let mut cx = content.x;
        if let PageRowKind::Filter { id, enabled } = &visual.kind
            && cx + 3 <= inner_right
        {
            let check_style = if is_drop_target || candidate || is_source {
                text_style
            } else if *enabled {
                text_style.fg(p.accent).bold()
            } else {
                text_style.fg(p.dim)
            };
            view.print(
                cx,
                content.y,
                if *enabled { "[x]" } else { "[ ]" },
                check_style,
            );
            hits.push((
                Rect::new(cx, content.y, 3, 1),
                Hit::Measure(MeasureAction::FilterToggle(id.clone())),
            ));
            cx = cx.saturating_add(4);
        }
        let right_w = text_width(&right_text);
        let right_x = inner_right.saturating_sub(right_w);
        let label_right = if right_x > cx { right_x } else { inner_right };
        if cx < inner_right {
            view.print(
                cx,
                content.y,
                &TableState::clip_text(&visual.label, label_right.saturating_sub(cx)),
                text_style,
            );
        }
        if right_w > 0 && right_x > content.x {
            view.print(right_x, content.y, &right_text, right_style);
        }
    }
    draw_pages_inspector(
        app,
        state,
        layout,
        layout_slots,
        recorder_filter_map,
        window_filters,
        window_disconnected,
        plan,
        view,
        detail,
        p,
        ticks,
        hits,
        btn,
        primary,
        danger,
        bold,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_pages_inspector(
    app: &Session,
    state: &mut MeasurementModal,
    layout: super::app::LayoutId,
    layout_slots: &[PanelRef; 4],
    recorder_filter_map: &std::collections::HashMap<u32, String>,
    window_filters: &std::collections::HashMap<PanelKey, String>,
    window_disconnected: &std::collections::HashSet<PanelKey>,
    plan: &ObservationPlan,
    view: &mut View<'_>,
    detail: Rect,
    p: &Palette,
    ticks: u64,
    hits: &mut Vec<(Rect, Hit)>,
    btn: Style,
    primary: Style,
    danger: Style,
    bold: Style,
) {
    let muted = st(p.muted);
    let dim = st(p.dim);
    let warning = Style::new().fg(p.warning).bold();
    let mut y = detail.y;
    let bottom = detail.bottom().saturating_sub(1);
    match state.selected_page.clone() {
        Some(PageItem::Filter(id)) => {
            let Some(filter) = state.filters.iter().find(|filter| filter.id == id).cloned() else {
                view.print(detail.x, y, "Filter not found.", dim);
                return;
            };
            let path = filter_path_name(&state.filters, &id);
            let parent_label = filter
                .parent
                .as_deref()
                .map(|parent| filter_assignment_name(&state.filters, parent))
                .unwrap_or_else(|| "none (top level)".to_string());
            let effective = filter_branch_text(&state.filters, &id);
            let chain_active = filter_branch_enabled(&state.filters, &id);
            let children = state
                .filters
                .iter()
                .filter(|candidate| candidate.parent.as_deref() == Some(id.as_str()))
                .count();
            let assigned_panels = window_filters
                .values()
                .filter(|filter_id| filter_in_branch(&state.filters, &id, filter_id))
                .count();
            let assigned_recorders = recorder_filter_map
                .values()
                .filter(|filter_id| filter_in_branch(&state.filters, &id, filter_id))
                .count();
            view.print(
                detail.x,
                y,
                &TableState::clip_text(&format!(" Filter · {path}"), detail.w),
                bold,
            );
            if y + 1 < bottom {
                view.hline(
                    detail.x,
                    y + 1,
                    detail.w.saturating_sub(1),
                    Line::thin(p.border_soft),
                );
            }
            y += 2;
            view.print(detail.x, y, "Name", muted);
            let name_rect = Rect::new(detail.x + 8, y, detail.w.saturating_sub(9), 1);
            draw_m_field(
                view,
                name_rect,
                state,
                MeasureInput::FilterName(id.clone()),
                if filter.name.is_empty() {
                    "(unnamed)"
                } else {
                    filter.name.as_str()
                },
                filter.name.is_empty(),
                p,
                ticks,
                hits,
            );
            y += 1;
            view.print(detail.x, y, "Text", muted);
            let text_rect = Rect::new(detail.x + 8, y, detail.w.saturating_sub(9), 1);
            draw_m_field(
                view,
                text_rect,
                state,
                MeasureInput::FilterText(id.clone()),
                if filter.text.is_empty() {
                    "(match everything)"
                } else {
                    filter.text.as_str()
                },
                filter.text.is_empty(),
                p,
                ticks,
                hits,
            );
            y += 1;
            view.print(detail.x, y, "Parent", muted);
            let max_parent = detail.w.saturating_sub(10);
            let parent_short = TableState::clip_text(&parent_label, max_parent.saturating_sub(2));
            let parent_display = format!("{parent_short} ▾");
            let pw = (text_width(&parent_display) as u16 + 1).min(max_parent);
            draw_m_button(
                hits,
                view,
                Rect::new(detail.x + 8, y, pw, 1),
                &parent_display,
                btn,
                MeasureAction::FilterParentMenu(id.clone()),
                true,
            );
            y += 1;
            let toggle_label = if filter.enabled { "Disable" } else { "Enable" };
            let toggle_style = if filter.enabled { btn } else { primary };
            draw_m_button(
                hits,
                view,
                Rect::new(detail.x, y, 9, 1),
                toggle_label,
                toggle_style,
                MeasureAction::FilterToggle(id.clone()),
                true,
            );
            view.print(
                detail.x + 10,
                y,
                &TableState::clip_text(
                    &format!(
                        "{} child filter{} · chain {}",
                        children,
                        if children == 1 { "" } else { "s" },
                        if chain_active { "active" } else { "off" }
                    ),
                    detail.w.saturating_sub(10),
                ),
                if chain_active { muted } else { warning },
            );
            y += 1;
            let effective_text = if effective.is_empty() {
                "(match everything)".to_string()
            } else {
                effective
            };
            view.print(
                detail.x,
                y,
                &TableState::clip_text(&format!(" Effective: {effective_text}"), detail.w),
                muted,
            );
            y += 1;
            view.print(
                detail.x,
                y,
                &TableState::clip_text(
                    &format!(
                        " Used by: {} panel{}, {} recorder{}",
                        assigned_panels,
                        if assigned_panels == 1 { "" } else { "s" },
                        assigned_recorders,
                        if assigned_recorders == 1 { "" } else { "s" }
                    ),
                    detail.w,
                ),
                muted,
            );
            y += 1;
            if y < bottom {
                draw_m_button(
                    hits,
                    view,
                    Rect::new(detail.x, y, 14, 1),
                    "+ Child Filter",
                    primary,
                    MeasureAction::FilterAddChild,
                    true,
                );
                draw_m_button(
                    hits,
                    view,
                    Rect::new(detail.x + 15, y, 8, 1),
                    "Delete",
                    danger,
                    MeasureAction::FilterDelete(id),
                    true,
                );
                y += 1;
            }
            if y < bottom {
                view.print(
                    detail.x,
                    y,
                    &TableState::clip_text(
                        "Drag onto another filter to nest, a panel/recorder to assign, or the source for top level.",
                        detail.w,
                    ),
                    dim,
                );
            }
        }
        Some(PageItem::Panel(key)) => {
            let pref = PanelRef {
                kind: key.kind,
                id: key.id,
            };
            let title = super::app::panel_title(app, pref);
            let slot = layout_slots
                .iter()
                .take(layout.slot_count())
                .position(|candidate| candidate.kind == key.kind && candidate.id == key.id)
                .map(|slot| layout.slot_labels()[slot]);
            let filter_id = window_filters.get(&key).cloned();
            let assigned = filter_id
                .as_deref()
                .map(|id| filter_assignment_name(&state.filters, id))
                .unwrap_or_else(|| "none".to_string());
            let effective = filter_id
                .as_deref()
                .map(|id| filter_branch_text(&state.filters, id))
                .unwrap_or_default();
            let branch_off = filter_id
                .as_deref()
                .is_some_and(|id| !filter_branch_enabled(&state.filters, id));
            let disconnected = window_disconnected.contains(&key) || branch_off;
            let instances = super::app::panel_instances(app, key.kind).len();
            view.print(
                detail.x,
                y,
                &TableState::clip_text(
                    &format!(" Panel · {} — {title}", key.kind.label()),
                    detail.w,
                ),
                bold,
            );
            if y + 1 < bottom {
                view.hline(
                    detail.x,
                    y + 1,
                    detail.w.saturating_sub(1),
                    Line::thin(p.border_soft),
                );
            }
            y += 2;
            let visibility = match slot {
                Some(slot) => format!("Shown in current layout: {slot} ({})", layout.label()),
                None => format!("Hidden in current layout ({})", layout.label()),
            };
            view.print(
                detail.x,
                y,
                &TableState::clip_text(&format!(" Instance: {title}"), detail.w),
                st(p.text),
            );
            y += 1;
            view.print(
                detail.x,
                y,
                &TableState::clip_text(&format!(" Visibility: {visibility}"), detail.w),
                if slot.is_some() { muted } else { dim },
            );
            y += 1;
            if key.kind.is_multi() {
                view.print(detail.x, y, "Name", muted);
                let name_rect = Rect::new(detail.x + 8, y, detail.w.saturating_sub(9), 1);
                draw_m_field(
                    view,
                    name_rect,
                    state,
                    MeasureInput::PanelName(key),
                    &title,
                    title.is_empty(),
                    p,
                    ticks,
                    hits,
                );
                y += 1;
            } else {
                view.print(detail.x, y, " Fixed singleton panel", dim);
                y += 1;
            }
            view.print(detail.x, y, "Filter", muted);
            let max_filter = detail.w.saturating_sub(10);
            let assigned_short = TableState::clip_text(&assigned, max_filter.saturating_sub(2));
            let filter_label = format!("{assigned_short} ▾");
            let fw = (text_width(&filter_label) as u16 + 1).min(max_filter);
            draw_m_button(
                hits,
                view,
                Rect::new(detail.x + 8, y, fw, 1),
                &filter_label,
                btn,
                MeasureAction::PanelFilterMenu(key),
                true,
            );
            y += 1;
            let link_style = if disconnected { warning } else { muted };
            view.print(
                detail.x,
                y,
                &TableState::clip_text(
                    &format!(
                        " Link: {}",
                        if disconnected {
                            "Disconnected"
                        } else {
                            "Connected"
                        }
                    ),
                    detail.w,
                ),
                link_style,
            );
            y += 1;
            if filter_id.is_some() {
                let effective_text = if effective.is_empty() {
                    "(match everything)".to_string()
                } else {
                    effective
                };
                view.print(
                    detail.x,
                    y,
                    &TableState::clip_text(&format!(" Effective: {effective_text}"), detail.w),
                    if branch_off { warning } else { muted },
                );
                y += 1;
            }
            view.print(detail.x, y, "Slot", muted);
            let slot_label = match slot {
                Some(slot) => format!("{slot} ▾"),
                None => "hidden ▾".to_string(),
            };
            let sw = (text_width(&slot_label) as u16 + 1).min(detail.w.saturating_sub(8));
            draw_m_button(
                hits,
                view,
                Rect::new(detail.x + 8, y, sw, 1),
                &slot_label,
                btn,
                MeasureAction::PanelSlotMenu(key),
                true,
            );
            y += 1;
            if y < bottom {
                let connect_label = if disconnected {
                    "Reconnect"
                } else {
                    "Disconnect"
                };
                draw_m_button(
                    hits,
                    view,
                    Rect::new(detail.x, y, 11, 1),
                    connect_label,
                    if disconnected { primary } else { btn },
                    MeasureAction::PanelToggleDisconnect(key),
                    true,
                );
                if key.kind.is_multi() {
                    draw_m_button(
                        hits,
                        view,
                        Rect::new(detail.x + 12, y, 8, 1),
                        "Delete",
                        danger,
                        MeasureAction::PanelDelete(key),
                        instances > 1,
                    );
                }
                y += 1;
            }
            if y < bottom {
                view.print(
                    detail.x,
                    y,
                    &TableState::clip_text(
                        "Drag onto a filter to assign, or onto Simulation / Replay to make direct.",
                        detail.w,
                    ),
                    dim,
                );
            }
        }
        Some(PageItem::Recorder(id)) => {
            let Some(recorder) = app
                .snap
                .recorders
                .iter()
                .find(|recorder| recorder.id == id)
                .cloned()
            else {
                view.print(detail.x, y, "Recorder not found.", dim);
                return;
            };
            let filter_id = recorder_filter_map.get(&id).cloned();
            let assigned = filter_id
                .as_deref()
                .map(|filter_id| filter_assignment_name(&state.filters, filter_id))
                .unwrap_or_else(|| "none".to_string());
            let effective = filter_id
                .as_deref()
                .map(|filter_id| filter_branch_text(&state.filters, filter_id))
                .unwrap_or_default();
            let branch_off = filter_id
                .as_deref()
                .is_some_and(|filter_id| !filter_branch_enabled(&state.filters, filter_id));
            view.print(
                detail.x,
                y,
                &TableState::clip_text(&format!(" Recorder · {}", recorder.name), detail.w),
                bold,
            );
            if y + 1 < bottom {
                view.hline(
                    detail.x,
                    y + 1,
                    detail.w.saturating_sub(1),
                    Line::thin(p.border_soft),
                );
            }
            y += 2;
            view.print(
                detail.x,
                y,
                &TableState::clip_text(
                    &format!(
                        " State: {} · File: {}",
                        if !recorder.enabled {
                            "Disconnected"
                        } else if recorder.recording {
                            "Recording"
                        } else {
                            "Connected"
                        },
                        if recorder.record_path.is_empty() {
                            "(default file name)"
                        } else {
                            recorder.record_path.as_str()
                        }
                    ),
                    detail.w,
                ),
                if recorder.enabled { muted } else { warning },
            );
            y += 1;
            let diagnostics = format!(
                " Written: {} · Filtered: {} · Errors: {}{}",
                recorder.frames_written,
                recorder.frames_filtered,
                recorder.write_errors,
                if recorder.last_error.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", recorder.last_error)
                }
            );
            view.print(
                detail.x,
                y,
                &TableState::clip_text(&diagnostics, detail.w),
                if recorder.write_errors > 0 {
                    warning
                } else {
                    dim
                },
            );
            y += 1;
            view.print(detail.x, y, "Filter", muted);
            let max_filter = detail.w.saturating_sub(10);
            let assigned_short = TableState::clip_text(&assigned, max_filter.saturating_sub(2));
            let filter_label = format!("{assigned_short} ▾");
            let fw = (text_width(&filter_label) as u16 + 1).min(max_filter);
            draw_m_button(
                hits,
                view,
                Rect::new(detail.x + 8, y, fw, 1),
                &filter_label,
                btn,
                MeasureAction::RecorderFilterMenu(id),
                true,
            );
            y += 1;
            if filter_id.is_some() {
                let effective_text = if effective.is_empty() {
                    "(match everything)".to_string()
                } else {
                    effective
                };
                view.print(
                    detail.x,
                    y,
                    &TableState::clip_text(&format!(" Effective: {effective_text}"), detail.w),
                    if branch_off { warning } else { muted },
                );
                y += 1;
            }
            if y < bottom {
                let connect_label = if recorder.enabled {
                    "Disconnect"
                } else {
                    "Connect"
                };
                draw_m_button(
                    hits,
                    view,
                    Rect::new(detail.x, y, 11, 1),
                    connect_label,
                    if recorder.enabled { btn } else { primary },
                    MeasureAction::RecorderEnable(id, !recorder.enabled),
                    true,
                );
                draw_m_button(
                    hits,
                    view,
                    Rect::new(detail.x + 12, y, 19, 1),
                    "Open in Recorders",
                    btn,
                    MeasureAction::RecorderOpen(id),
                    true,
                );
                y += 1;
            }
            if y < bottom {
                view.print(
                    detail.x,
                    y,
                    &TableState::clip_text(
                        "Drag onto a filter to assign, or onto Simulation / Replay to make direct.",
                        detail.w,
                    ),
                    dim,
                );
            }
        }
        Some(PageItem::Root) => {
            let filter_count = state.filters.len();
            let panel_count = PanelKind::ALL
                .iter()
                .map(|kind| super::app::panel_instances(app, *kind).len())
                .sum::<usize>();
            let recorder_count = app.snap.recorders.len();
            view.print(
                detail.x,
                y,
                &TableState::clip_text(" Source · Simulation / Replay", detail.w),
                bold,
            );
            if y + 1 < bottom {
                view.hline(
                    detail.x,
                    y + 1,
                    detail.w.saturating_sub(1),
                    Line::thin(p.border_soft),
                );
            }
            y += 2;
            view.print(
                detail.x,
                y,
                &TableState::clip_text(
                    &format!(
                        " Filters: {filter_count} · Panels: {panel_count} · Recorders: {recorder_count}"
                    ),
                    detail.w,
                ),
                st(p.text),
            );
            y += 1;
            view.print(
                detail.x,
                y,
                &TableState::clip_text(
                    &format!(
                        " Plan: {} · {} filter(s) · {} consumer(s)",
                        plan_summary(plan),
                        plan.filters.len(),
                        plan.consumer_count
                    ),
                    detail.w,
                ),
                if plan.errors() > 0 {
                    Style::new().fg(p.error).bold()
                } else if plan.warnings() > 0 {
                    Style::new().fg(p.warning).bold()
                } else {
                    muted
                },
            );
            y += 1;
            for issue in plan.issues.iter().take(4) {
                if y >= bottom {
                    break;
                }
                let style = match issue.severity {
                    ObservationSeverity::Error => Style::new().fg(p.error),
                    ObservationSeverity::Warning => Style::new().fg(p.warning),
                };
                view.print(
                    detail.x,
                    y,
                    &TableState::clip_text(&format!(" ! {}", issue.text()), detail.w),
                    style,
                );
                y += 1;
            }
            if plan.issues.len() > 4 && y < bottom {
                view.print(
                    detail.x,
                    y,
                    &TableState::clip_text(
                        &format!(" ... {} more issue(s)", plan.issues.len() - 4),
                        detail.w,
                    ),
                    dim,
                );
                y += 1;
            }
            y += 1;
            view.print(
                detail.x,
                y,
                &TableState::clip_text(
                    " Direct children have no Input filter; children under a Filter",
                    detail.w,
                ),
                muted,
            );
            y += 1;
            view.print(
                detail.x,
                y,
                &TableState::clip_text(
                    " use that branch (AND along nested filters, OR within one text).",
                    detail.w,
                ),
                muted,
            );
            y += 2;
            view.print(
                detail.x,
                y,
                &TableState::clip_text(
                    " Drag a panel/recorder here to detach its filter; drag a child",
                    detail.w,
                ),
                dim,
            );
            y += 1;
            view.print(
                detail.x,
                y,
                &TableState::clip_text(" filter here to move it to the top level.", detail.w),
                dim,
            );
        }
        None => {
            view.print(detail.x, y, " Select a filter, panel or recorder.", muted);
            y += 2;
            view.print(detail.x, y, " Drag filters onto filters to nest.", dim);
            y += 1;
            view.print(
                detail.x,
                y,
                " Drag panels or recorders onto filters to assign.",
                dim,
            );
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
            filter.groups,
            vec![FrameFilter {
                tokens: vec![
                    crate::observation::FrameFilterToken::Can {
                        channel: None,
                        id: 0x100,
                        ext: false,
                    },
                    crate::observation::FrameFilterToken::Can {
                        channel: Some(0),
                        id: 0x3F4,
                        ext: true,
                    },
                    crate::observation::FrameFilterToken::Fr { bus: 0, slot: 13 },
                ],
            }]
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

    #[test]
    fn nested_filter_chains_and_sanitize_handle_cycles_and_order() {
        let mut filters = vec![
            NativeFilter {
                id: "f1".into(),
                name: "Root".into(),
                text: "100".into(),
                enabled: true,
                parent: None,
            },
            NativeFilter {
                id: "f2".into(),
                name: "Child".into(),
                text: "200".into(),
                enabled: true,
                parent: Some("f1".into()),
            },
            NativeFilter {
                id: "f3".into(),
                name: "Grandchild".into(),
                text: "FR0:13".into(),
                enabled: false,
                parent: Some("f2".into()),
            },
            NativeFilter {
                id: "f4".into(),
                name: "Orphan".into(),
                text: String::new(),
                enabled: true,
                parent: Some("missing".into()),
            },
        ];
        assert_eq!(
            filter_chain(&filters, "f3")
                .iter()
                .map(|filter| filter.id.as_str())
                .collect::<Vec<_>>(),
            vec!["f1", "f2", "f3"]
        );
        assert_eq!(
            filter_tree_order(&filters),
            vec![
                ("f1".to_string(), 0),
                ("f2".to_string(), 1),
                ("f3".to_string(), 2),
                ("f4".to_string(), 0),
            ]
        );
        assert_eq!(filter_branch_text(&filters, "f3"), "100 & 200 & FR0:13");
        assert!(filter_branch_enabled(&filters, "f2"));
        assert!(!filter_branch_enabled(&filters, "f3"));
        assert!(filter_in_branch(&filters, "f1", "f3"));
        assert!(!filter_in_branch(&filters, "f3", "f1"));

        let chain = MeasurementFilter::from_chain(["100, 101", "CAN1:100"]);
        assert!(chain.matches(Some(FilterTarget::Can {
            ch: 0,
            id: 0x100,
            ext: false,
        })));
        assert!(!chain.matches(Some(FilterTarget::Can {
            ch: 1,
            id: 0x100,
            ext: false,
        })));
        assert!(!chain.matches(Some(FilterTarget::Can {
            ch: 0,
            id: 0x101,
            ext: false,
        })));

        let root_filter = record_filter_for_chain(&filters, "f1");
        assert!(root_filter.admits_can(0, 0x100, false));
        assert!(!root_filter.admits_can(0, 0x200, false));
        let disjoint = record_filter_for_chain(&filters, "f2");
        assert!(disjoint.deny_can, "100 AND 200 admits no CAN id");
        assert!(!disjoint.admits_can(0, 0x100, false));
        assert!(!disjoint.admits_can(0, 0x200, false));

        // Break a cycle and a missing parent; both become top-level roots.
        filters[0].parent = Some("f3".into());
        filters[3].parent = Some("missing".into());
        sanitize_filters(&mut filters);
        assert_eq!(filters[0].parent, None);
        assert_eq!(filters[1].parent.as_deref(), Some("f1"));
        assert_eq!(filters[2].parent.as_deref(), Some("f2"));
        assert_eq!(filters[3].parent, None);
    }
}
