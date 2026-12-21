//! Shared AND/OR/NOT filter tree for the observation panels.
//!
//! The grammar and evaluation match the former Web UI: numeric fields compare
//! as numbers, text fields compare case-insensitively, blank rules and empty
//! groups are ignored, and a pruned tree is always a group. Each panel maps
//! its own row projection onto the field names declared by its [`FilterScope`].

use canvat::{ScrollState, TextInputState};
use serde::{Deserialize, Serialize};

use super::app::{PanelKey, PanelKind};
use super::model::{ChartSeries, MessageRow, StateRowView, StatsRow, TraceRow, ValueCard};

pub(super) const MAX_GROUP_DEPTH: usize = 3;
const MAX_CHILDREN: usize = 32;
const MAX_NODES: usize = MAX_CHILDREN * 2;
const MAX_VALUE_CHARS: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum FilterLogic {
    #[default]
    And,
    Or,
}

impl FilterLogic {
    pub(super) fn label(self) -> &'static str {
        match self {
            FilterLogic::And => "AND",
            FilterLogic::Or => "OR",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum FilterOp {
    Contains,
    NotContains,
    Equals,
    NotEquals,
    Gte,
    Lte,
    Gt,
    Lt,
}

impl FilterOp {
    pub(super) fn label(self) -> &'static str {
        match self {
            FilterOp::Contains => "contains",
            FilterOp::NotContains => "does not contain",
            FilterOp::Equals => "equals",
            FilterOp::NotEquals => "is not",
            FilterOp::Gte => "≥",
            FilterOp::Lte => "≤",
            FilterOp::Gt => ">",
            FilterOp::Lt => "<",
        }
    }
}

const TEXT_OPS: [FilterOp; 4] = [
    FilterOp::Contains,
    FilterOp::NotContains,
    FilterOp::Equals,
    FilterOp::NotEquals,
];

const NUMBER_OPS: [FilterOp; 6] = [
    FilterOp::Equals,
    FilterOp::NotEquals,
    FilterOp::Gte,
    FilterOp::Lte,
    FilterOp::Gt,
    FilterOp::Lt,
];

fn ops_for(numeric: bool) -> &'static [FilterOp] {
    if numeric { &NUMBER_OPS } else { &TEXT_OPS }
}

fn op_allowed(op: FilterOp, numeric: bool) -> bool {
    ops_for(numeric).contains(&op)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(super) enum FilterNode {
    Rule {
        field: String,
        op: FilterOp,
        value: String,
    },
    Group {
        #[serde(default)]
        op: FilterLogic,
        #[serde(default)]
        negate: bool,
        #[serde(default)]
        children: Vec<FilterNode>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct FilterGroup {
    #[serde(default)]
    pub op: FilterLogic,
    #[serde(default)]
    pub negate: bool,
    #[serde(default)]
    pub children: Vec<FilterNode>,
}

impl FilterGroup {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn is_active(&self) -> bool {
        self.rule_count() > 0
    }

    pub(super) fn rule_count(&self) -> usize {
        self.prune().children.iter().map(count_rules).sum()
    }

    pub(super) fn prune(&self) -> FilterGroup {
        self.pruned_inner()
    }

    fn pruned_inner(&self) -> FilterGroup {
        let children = self
            .children
            .iter()
            .filter_map(prune_node)
            .collect::<Vec<_>>();
        FilterGroup {
            op: self.op,
            negate: self.negate,
            children,
        }
    }

    pub(super) fn matches_with<F>(&self, fields: &[FilterFieldSpec], read: F) -> bool
    where
        F: Fn(&str) -> String,
    {
        let active = self.prune();
        if active.children.is_empty() {
            return true;
        }
        matches_parts(active.op, active.negate, &active.children, fields, &read)
    }

    pub(super) fn summary(&self, fields: &[FilterFieldSpec]) -> String {
        let active = self.prune();
        if active.children.is_empty() {
            return String::new();
        }
        let mut shown = 0usize;
        describe_parts(
            active.op,
            active.negate,
            &active.children,
            fields,
            &mut shown,
        )
    }
}

fn count_rules(node: &FilterNode) -> usize {
    match node {
        FilterNode::Rule { .. } => 1,
        FilterNode::Group { children, .. } => children.iter().map(count_rules).sum(),
    }
}

fn prune_node(node: &FilterNode) -> Option<FilterNode> {
    match node {
        FilterNode::Rule { field, op, value } => {
            if value.trim().is_empty() {
                None
            } else {
                Some(FilterNode::Rule {
                    field: field.clone(),
                    op: *op,
                    value: value.clone(),
                })
            }
        }
        FilterNode::Group {
            op,
            negate,
            children,
        } => {
            let children = children.iter().filter_map(prune_node).collect::<Vec<_>>();
            if children.is_empty() {
                None
            } else {
                Some(FilterNode::Group {
                    op: *op,
                    negate: *negate,
                    children,
                })
            }
        }
    }
}

fn field_numeric(fields: &[FilterFieldSpec], key: &str) -> bool {
    fields
        .iter()
        .find(|field| field.key == key)
        .is_some_and(|field| field.numeric)
}

fn matches_parts<F>(
    op: FilterLogic,
    negate: bool,
    children: &[FilterNode],
    fields: &[FilterFieldSpec],
    read: &F,
) -> bool
where
    F: Fn(&str) -> String,
{
    let hit = match op {
        FilterLogic::And => children
            .iter()
            .all(|child| matches_node(child, fields, read)),
        FilterLogic::Or => children
            .iter()
            .any(|child| matches_node(child, fields, read)),
    };
    if negate { !hit } else { hit }
}

fn matches_node<F>(node: &FilterNode, fields: &[FilterFieldSpec], read: &F) -> bool
where
    F: Fn(&str) -> String,
{
    match node {
        FilterNode::Rule { field, op, value } => matches_rule(field, *op, value, fields, read),
        FilterNode::Group {
            op,
            negate,
            children,
        } => matches_parts(*op, *negate, children, fields, read),
    }
}

fn matches_rule<F>(
    field: &str,
    op: FilterOp,
    value: &str,
    fields: &[FilterFieldSpec],
    read: &F,
) -> bool
where
    F: Fn(&str) -> String,
{
    let needle = value.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    let raw = read(field);
    if field_numeric(fields, field) && !matches!(op, FilterOp::Contains | FilterOp::NotContains) {
        let (Ok(left), Ok(right)) = (raw.trim().parse::<f64>(), needle.parse::<f64>()) else {
            return false;
        };
        if !left.is_finite() || !right.is_finite() {
            return false;
        }
        return match op {
            FilterOp::Equals => left == right,
            FilterOp::NotEquals => left != right,
            FilterOp::Gte => left >= right,
            FilterOp::Lte => left <= right,
            FilterOp::Gt => left > right,
            FilterOp::Lt => left < right,
            FilterOp::Contains | FilterOp::NotContains => unreachable!(),
        };
    }
    let raw = raw.to_lowercase();
    let hit = match op {
        FilterOp::Contains | FilterOp::NotContains => raw.contains(&needle),
        _ => raw == needle,
    };
    if matches!(op, FilterOp::NotContains | FilterOp::NotEquals) {
        !hit
    } else {
        hit
    }
}

fn describe_parts(
    op: FilterLogic,
    negate: bool,
    children: &[FilterNode],
    fields: &[FilterFieldSpec],
    shown: &mut usize,
) -> String {
    let mut parts = Vec::new();
    for child in children {
        match child {
            FilterNode::Rule { field, op, value } => {
                if *shown >= 4 {
                    parts.push("…".to_string());
                    break;
                }
                *shown += 1;
                let label = fields
                    .iter()
                    .find(|spec| spec.key == field)
                    .map(|spec| spec.label)
                    .unwrap_or(field.as_str());
                parts.push(format!("{label} {} {value}", op.label()));
            }
            FilterNode::Group {
                op,
                negate,
                children,
            } => {
                parts.push(describe_parts(*op, *negate, children, fields, shown));
            }
        }
    }
    let joined = parts.join(match op {
        FilterLogic::And => " AND ",
        FilterLogic::Or => " OR ",
    });
    if negate {
        format!("NOT ({joined})")
    } else {
        format!("({joined})")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FilterFieldSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub numeric: bool,
}

impl FilterFieldSpec {
    const fn text(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            numeric: false,
        }
    }

    const fn num(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            numeric: true,
        }
    }
}

const SIGNAL_FIELDS: [FilterFieldSpec; 6] = [
    FilterFieldSpec::text("signal", "Signal"),
    FilterFieldSpec::text("label", "Label"),
    FilterFieldSpec::text("bus", "Bus"),
    FilterFieldSpec::text("frame", "Frame"),
    FilterFieldSpec::text("path", "Frame / PDU"),
    FilterFieldSpec::text("unit", "Unit"),
];

const MESSAGE_FIELDS: [FilterFieldSpec; 4] = [
    FilterFieldSpec::text("name", "Name"),
    FilterFieldSpec::text("id", "ID"),
    FilterFieldSpec::text("kind", "Kind"),
    FilterFieldSpec::text("data", "Data"),
];

const STATS_FIELDS: [FilterFieldSpec; 6] = [
    FilterFieldSpec::text("label", "Label"),
    FilterFieldSpec::text("bus", "Bus"),
    FilterFieldSpec::num("count", "Count"),
    FilterFieldSpec::num("avgMs", "Avg cycle (ms)"),
    FilterFieldSpec::num("jitterMs", "Jitter (ms)"),
    FilterFieldSpec::num("len", "Length"),
];

const TRACE_FIELDS: [FilterFieldSpec; 7] = [
    FilterFieldSpec::text("direction", "Direction (Rx/Tx)"),
    FilterFieldSpec::text("name", "Name"),
    FilterFieldSpec::text("id", "ID"),
    FilterFieldSpec::text("data", "Data"),
    FilterFieldSpec::text("kind", "Kind"),
    FilterFieldSpec::text("decoded", "Decoded (yes/no)"),
    FilterFieldSpec::num("time", "Time (s)"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum FilterScope {
    Signal,
    Message,
    Stats,
    Trace,
}

impl FilterScope {
    pub(super) fn label(self) -> &'static str {
        match self {
            FilterScope::Signal => "Signal",
            FilterScope::Message => "Message",
            FilterScope::Stats => "Message stats",
            FilterScope::Trace => "Trace",
        }
    }

    pub(super) fn fields(self) -> &'static [FilterFieldSpec] {
        match self {
            FilterScope::Signal => &SIGNAL_FIELDS,
            FilterScope::Message => &MESSAGE_FIELDS,
            FilterScope::Stats => &STATS_FIELDS,
            FilterScope::Trace => &TRACE_FIELDS,
        }
    }

    pub(super) fn field(self, key: &str) -> Option<&'static FilterFieldSpec> {
        self.fields().iter().find(|field| field.key == key)
    }
}

pub(super) fn panel_scope(kind: PanelKind) -> Option<FilterScope> {
    match kind {
        PanelKind::Trace => Some(FilterScope::Trace),
        PanelKind::Messages => Some(FilterScope::Message),
        PanelKind::Statistics => Some(FilterScope::Stats),
        PanelKind::Graphic | PanelKind::Values | PanelKind::State => Some(FilterScope::Signal),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct SavedFilter {
    pub id: String,
    pub name: String,
    pub scope: FilterScope,
    pub filter: FilterGroup,
}

fn normalize_logic(value: Option<&serde_json::Value>) -> FilterLogic {
    match value.and_then(|value| value.as_str()) {
        Some("or") => FilterLogic::Or,
        _ => FilterLogic::And,
    }
}

fn parse_op(raw: &str) -> Option<FilterOp> {
    match raw {
        "contains" => Some(FilterOp::Contains),
        "notContains" => Some(FilterOp::NotContains),
        "equals" => Some(FilterOp::Equals),
        "notEquals" => Some(FilterOp::NotEquals),
        "gte" => Some(FilterOp::Gte),
        "lte" => Some(FilterOp::Lte),
        "gt" => Some(FilterOp::Gt),
        "lt" => Some(FilterOp::Lt),
        _ => None,
    }
}

fn parse_filter_node(
    raw: &serde_json::Value,
    scope: FilterScope,
    depth: usize,
    nodes: &mut usize,
) -> Option<FilterNode> {
    let entry = raw.as_object()?;
    // A group may nest up to MAX_GROUP_DEPTH levels; its rule children sit
    // one level deeper so conditions inside the deepest group stay valid.
    if depth > MAX_GROUP_DEPTH + 1 {
        return None;
    }
    match entry.get("kind").and_then(|value| value.as_str()) {
        Some("rule") => {
            if *nodes >= MAX_NODES {
                return None;
            }
            let field_key = entry.get("field").and_then(|value| value.as_str())?;
            let spec = scope.field(field_key)?;
            let op = parse_op(entry.get("op").and_then(|value| value.as_str())?)?;
            if !op_allowed(op, spec.numeric) {
                return None;
            }
            let value = entry
                .get("value")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .chars()
                .take(MAX_VALUE_CHARS)
                .collect::<String>();
            *nodes += 1;
            Some(FilterNode::Rule {
                field: spec.key.to_string(),
                op,
                value,
            })
        }
        Some("group") => Some(FilterNode::Group {
            op: normalize_logic(entry.get("op")),
            negate: entry.get("negate").and_then(|value| value.as_bool()) == Some(true),
            children: entry
                .get("children")
                .and_then(|value| value.as_array())
                .map(|children| {
                    children
                        .iter()
                        .take(MAX_CHILDREN)
                        .filter_map(|child| parse_filter_node(child, scope, depth + 1, nodes))
                        .collect()
                })
                .unwrap_or_default(),
        }),
        _ => None,
    }
}

pub(super) fn normalize_filter(value: &serde_json::Value, scope: FilterScope) -> FilterGroup {
    let Some(entry) = value.as_object() else {
        return FilterGroup::default();
    };
    // The Web root was a bare group object (`op`/`negate`/`children`); our
    // persisted root omits `kind` too, while nested nodes always carry it.
    let root = if entry.get("kind").and_then(|value| value.as_str()) == Some("rule") {
        return FilterGroup::default();
    } else if entry.get("kind").and_then(|value| value.as_str()) == Some("group")
        || entry.contains_key("children")
    {
        Some(FilterNode::Group {
            op: normalize_logic(entry.get("op")),
            negate: entry.get("negate").and_then(|value| value.as_bool()) == Some(true),
            children: entry
                .get("children")
                .and_then(|value| value.as_array())
                .map(|children| {
                    let mut nodes = 0usize;
                    children
                        .iter()
                        .take(MAX_CHILDREN)
                        .filter_map(|child| parse_filter_node(child, scope, 1, &mut nodes))
                        .collect()
                })
                .unwrap_or_default(),
        })
    } else {
        None
    };
    match root {
        Some(FilterNode::Group {
            op,
            negate,
            children,
        }) => FilterGroup::new_from(op, negate, children).prune(),
        _ => FilterGroup::default(),
    }
}

impl FilterGroup {
    fn new_from(op: FilterLogic, negate: bool, children: Vec<FilterNode>) -> Self {
        Self {
            op,
            negate,
            children,
        }
    }
}

pub(super) fn normalize_library(value: &serde_json::Value) -> Vec<SavedFilter> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut used = std::collections::HashSet::new();
    for raw in entries.iter().take(32) {
        let Some(entry) = raw.as_object() else {
            continue;
        };
        let scope = match entry.get("scope").and_then(|value| value.as_str()) {
            Some("signal") => FilterScope::Signal,
            Some("message") => FilterScope::Message,
            Some("stats") => FilterScope::Stats,
            Some("trace") => FilterScope::Trace,
            _ => continue,
        };
        let name = entry
            .get("name")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(|name| name.chars().take(40).collect::<String>());
        let Some(name) = name else {
            continue;
        };
        let id = entry
            .get("id")
            .and_then(|value| value.as_str())
            .filter(|id| !id.is_empty() && !used.contains(*id))
            .map(str::to_string)
            .unwrap_or_else(|| format!("flt-{}", out.len() + 1));
        if !used.insert(id.clone()) {
            continue;
        }
        let filter = entry
            .get("filter")
            .map(|value| normalize_filter(value, scope))
            .unwrap_or_default();
        if !filter.is_active() {
            continue;
        }
        out.push(SavedFilter {
            id,
            name,
            scope,
            filter,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Display-panel adapters
// ---------------------------------------------------------------------------

fn frame_of(path: &str) -> &str {
    path.split(" / ").next().unwrap_or("")
}

pub(super) fn matches_trace(filter: &FilterGroup, row: &TraceRow) -> bool {
    filter.matches_with(FilterScope::Trace.fields(), |field| match field {
        "direction" => row.dir.to_string(),
        "name" => row.name.clone(),
        "id" => row.addr.clone(),
        "data" => row.data.clone(),
        "kind" => row.kind.to_string(),
        "decoded" => {
            if row.name.is_empty() {
                "no".to_string()
            } else {
                "yes".to_string()
            }
        }
        "time" => format!("{}", row.t_us as f64 / 1e6),
        _ => String::new(),
    })
}

pub(super) fn matches_message(filter: &FilterGroup, row: &MessageRow) -> bool {
    filter.matches_with(FilterScope::Message.fields(), |field| match field {
        "name" => row.name.clone(),
        "id" => row.addr.clone(),
        "kind" => row.kind.to_string(),
        "data" => row.data.clone(),
        _ => String::new(),
    })
}

pub(super) fn matches_stats(filter: &FilterGroup, row: &StatsRow) -> bool {
    filter.matches_with(FilterScope::Stats.fields(), |field| match field {
        "label" => row.label.clone(),
        "bus" => row.bus.clone(),
        "count" => row.count.to_string(),
        "avgMs" => row.avg_ms.clone(),
        "jitterMs" => row.jitter_ms.clone(),
        "len" => row.len.to_string(),
        _ => String::new(),
    })
}

fn matches_signal_fields(
    filter: &FilterGroup,
    name: &str,
    label: &str,
    bus: &str,
    path: &str,
    unit: &str,
) -> bool {
    filter.matches_with(FilterScope::Signal.fields(), |field| match field {
        "signal" => name.to_string(),
        "label" => label.to_string(),
        "bus" => bus.to_string(),
        "frame" => frame_of(path).to_string(),
        "path" => path.to_string(),
        "unit" => unit.to_string(),
        _ => String::new(),
    })
}

pub(super) fn matches_signal_meta(
    filter: &FilterGroup,
    name: &str,
    label: &str,
    bus: &str,
    path: &str,
    unit: &str,
) -> bool {
    matches_signal_fields(filter, name, label, bus, path, unit)
}

pub(super) fn matches_chart_series(filter: &FilterGroup, row: &ChartSeries) -> bool {
    matches_signal_fields(filter, &row.name, &row.name, &row.bus, &row.path, &row.unit)
}

pub(super) fn matches_value_card(filter: &FilterGroup, row: &ValueCard) -> bool {
    matches_signal_fields(
        filter, &row.name, &row.label, &row.bus, &row.path, &row.unit,
    )
}

pub(super) fn matches_state_row(filter: &FilterGroup, row: &StateRowView) -> bool {
    matches_signal_fields(filter, &row.name, &row.name, &row.bus, &row.path, &row.unit)
}

// ---------------------------------------------------------------------------
// Filter editor modal state and tree edits
// ---------------------------------------------------------------------------

pub(super) type FilterPath = Vec<usize>;

#[derive(Clone, Debug)]
pub(super) enum FilterAction {
    Close,
    Apply,
    Clear,
    AddRule(FilterPath),
    AddGroup(FilterPath),
    Remove(FilterPath),
    ToggleNegate(FilterPath),
    CycleLogic(FilterPath),
    CycleField(FilterPath),
    CycleOp(FilterPath),
    EditValue(FilterPath),
    FocusSaveName,
    Save,
    DeleteSaved,
    SelectSaved(String),
}

pub(super) struct FilterModal {
    pub key: PanelKey,
    pub scope: FilterScope,
    pub draft: FilterGroup,
    pub value_input: Option<(FilterPath, TextInputState)>,
    pub save_name: TextInputState,
    pub save_name_active: bool,
    pub library_selected: Option<String>,
    pub error: String,
    pub scroll: ScrollState,
}

impl FilterModal {
    pub(super) fn new(key: PanelKey, scope: FilterScope, draft: FilterGroup) -> Self {
        Self {
            key,
            scope,
            draft,
            value_input: None,
            save_name: TextInputState::new(),
            save_name_active: false,
            library_selected: None,
            error: String::new(),
            scroll: ScrollState::new(),
        }
    }
}

fn parts_in<'a>(
    op: &'a mut FilterLogic,
    negate: &'a mut bool,
    children: &'a mut Vec<FilterNode>,
    path: &[usize],
) -> Option<(&'a mut FilterLogic, &'a mut bool, &'a mut Vec<FilterNode>)> {
    if path.is_empty() {
        return Some((op, negate, children));
    }
    let (&first, rest) = path.split_first()?;
    match children.get_mut(first)? {
        FilterNode::Group {
            op,
            negate,
            children,
        } => parts_in(op, negate, children, rest),
        FilterNode::Rule { .. } => None,
    }
}

fn group_parts_mut<'a>(
    root: &'a mut FilterGroup,
    path: &[usize],
) -> Option<(&'a mut FilterLogic, &'a mut bool, &'a mut Vec<FilterNode>)> {
    parts_in(&mut root.op, &mut root.negate, &mut root.children, path)
}

fn node_in<'a>(
    children: &'a mut [FilterNode],
    first: usize,
    rest: &[usize],
) -> Option<&'a mut FilterNode> {
    let node = children.get_mut(first)?;
    if rest.is_empty() {
        return Some(node);
    }
    match node {
        FilterNode::Group { children, .. } => {
            let (&next, tail) = rest.split_first()?;
            node_in(children, next, tail)
        }
        FilterNode::Rule { .. } => None,
    }
}

fn node_mut<'a>(root: &'a mut FilterGroup, path: &[usize]) -> Option<&'a mut FilterNode> {
    let (&first, rest) = path.split_first()?;
    node_in(&mut root.children, first, rest)
}

pub(super) fn node_at<'a>(root: &'a FilterGroup, path: &[usize]) -> Option<&'a FilterNode> {
    let (&first, rest) = path.split_first()?;
    let mut node = root.children.get(first)?;
    for &index in rest {
        let FilterNode::Group { children, .. } = node else {
            return None;
        };
        node = children.get(index)?;
    }
    Some(node)
}

impl FilterModal {
    pub(super) fn add_rule(&mut self, group: &[usize]) {
        let fields = self.scope.fields();
        let Some(spec) = fields.first() else {
            return;
        };
        if let Some((_, _, children)) = group_parts_mut(&mut self.draft, group) {
            children.push(FilterNode::Rule {
                field: spec.key.to_string(),
                op: ops_for(spec.numeric)[0],
                value: String::new(),
            });
            self.error.clear();
        }
    }

    pub(super) fn add_group(&mut self, group: &[usize]) {
        if group.len() >= MAX_GROUP_DEPTH {
            return;
        }
        if let Some((_, _, children)) = group_parts_mut(&mut self.draft, group) {
            children.push(FilterNode::Group {
                op: FilterLogic::And,
                negate: false,
                children: Vec::new(),
            });
            self.error.clear();
        }
    }

    pub(super) fn remove(&mut self, path: &[usize]) {
        let Some((&index, parent)) = path.split_last() else {
            return;
        };
        if let Some((_, _, children)) = group_parts_mut(&mut self.draft, parent)
            && index < children.len()
        {
            children.remove(index);
        }
        self.value_input = None;
        self.error.clear();
    }

    pub(super) fn toggle_negate(&mut self, group: &[usize]) {
        if let Some((_, negate, _)) = group_parts_mut(&mut self.draft, group) {
            *negate = !*negate;
        }
    }

    pub(super) fn cycle_logic(&mut self, group: &[usize]) {
        if let Some((op, _, _)) = group_parts_mut(&mut self.draft, group) {
            *op = match *op {
                FilterLogic::And => FilterLogic::Or,
                FilterLogic::Or => FilterLogic::And,
            };
        }
    }

    pub(super) fn cycle_field(&mut self, path: &[usize]) {
        let fields = self.scope.fields();
        let Some(node) = node_mut(&mut self.draft, path) else {
            return;
        };
        let FilterNode::Rule { field, op, .. } = node else {
            return;
        };
        let current = fields
            .iter()
            .position(|spec| spec.key == *field)
            .unwrap_or(0);
        let spec = &fields[(current + 1) % fields.len()];
        *field = spec.key.to_string();
        if !op_allowed(*op, spec.numeric) {
            *op = ops_for(spec.numeric)[0];
        }
    }

    pub(super) fn cycle_op(&mut self, path: &[usize]) {
        let fields = self.scope.fields();
        let Some(node) = node_mut(&mut self.draft, path) else {
            return;
        };
        let FilterNode::Rule { field, op, .. } = node else {
            return;
        };
        let numeric = fields
            .iter()
            .find(|spec| spec.key == *field)
            .is_some_and(|spec| spec.numeric);
        let ops = ops_for(numeric);
        let current = ops
            .iter()
            .position(|candidate| candidate == op)
            .unwrap_or(0);
        *op = ops[(current + 1) % ops.len()];
    }

    pub(super) fn start_value_input(&mut self, path: &[usize]) {
        self.value_input = None;
        self.save_name_active = false;
        let value = node_mut(&mut self.draft, path)
            .and_then(|node| match node {
                FilterNode::Rule { value, .. } => Some(value.clone()),
                FilterNode::Group { .. } => None,
            })
            .unwrap_or_default();
        let mut input = TextInputState::with_text(value);
        input.move_line_edge(1, true, false);
        self.value_input = Some((path.to_vec(), input));
        self.error.clear();
    }

    pub(super) fn commit_value_input(&mut self) {
        self.value_input = None;
    }

    pub(super) fn value_input_changed(&mut self) {
        let Some((path, input)) = self.value_input.as_mut() else {
            return;
        };
        let text = input.text().to_string();
        if let Some(node) = node_mut(&mut self.draft, path)
            && let FilterNode::Rule { value, .. } = node
        {
            *value = text;
        }
    }

    pub(super) fn apply_draft(&self) -> FilterGroup {
        self.draft.prune()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(field: &str, op: FilterOp, value: &str) -> FilterNode {
        FilterNode::Rule {
            field: field.to_string(),
            op,
            value: value.to_string(),
        }
    }

    #[test]
    fn blank_rules_and_empty_groups_are_pruned() {
        let group = FilterGroup {
            op: FilterLogic::And,
            negate: false,
            children: vec![
                rule("name", FilterOp::Contains, "  "),
                FilterNode::Group {
                    op: FilterLogic::Or,
                    negate: false,
                    children: vec![rule("name", FilterOp::Contains, "Engine")],
                },
                FilterNode::Group {
                    op: FilterLogic::And,
                    negate: false,
                    children: vec![],
                },
            ],
        };
        assert!(group.is_active());
        assert_eq!(group.rule_count(), 1);
        let pruned = group.prune();
        assert_eq!(pruned.children.len(), 1);
        assert_eq!(
            group.summary(FilterScope::Message.fields()),
            "((Name contains Engine))"
        );
    }

    #[test]
    fn tree_matches_and_or_not_and_numeric_fields() {
        let filter = FilterGroup {
            op: FilterLogic::And,
            negate: false,
            children: vec![
                FilterNode::Group {
                    op: FilterLogic::Or,
                    negate: false,
                    children: vec![
                        rule("name", FilterOp::Contains, "Engine"),
                        rule("id", FilterOp::Equals, "0x200"),
                    ],
                },
                FilterNode::Group {
                    op: FilterLogic::And,
                    negate: true,
                    children: vec![rule("kind", FilterOp::Equals, "fr")],
                },
            ],
        };
        let read = |name: &str, id: &str, kind: &str| {
            let name = name.to_string();
            let id = id.to_string();
            let kind = kind.to_string();
            move |field: &str| match field {
                "name" => name.clone(),
                "id" => id.clone(),
                "kind" => kind.clone(),
                _ => String::new(),
            }
        };
        let fields = FilterScope::Message.fields();
        assert!(filter.matches_with(fields, read("EngineSpeed", "0x100", "can")));
        assert!(filter.matches_with(fields, read("Other", "0x200", "can")));
        assert!(!filter.matches_with(fields, read("Other", "0x200", "fr")));
        assert!(!filter.matches_with(fields, read("Other", "0x300", "can")));
        let negated_empty = FilterGroup {
            op: FilterLogic::And,
            negate: true,
            children: vec![],
        };
        assert!(negated_empty.matches_with(fields, read("Other", "0x300", "can")));

        let stats = FilterGroup {
            op: FilterLogic::And,
            negate: false,
            children: vec![
                rule("count", FilterOp::Gte, "10"),
                rule("avgMs", FilterOp::Lt, "20"),
            ],
        };
        let stats_fields = FilterScope::Stats.fields();
        let stats_read = |field: &str| match field {
            "count" => "12".to_string(),
            "avgMs" => "12.5".to_string(),
            _ => String::new(),
        };
        assert!(stats.matches_with(stats_fields, stats_read));
        let bad = FilterGroup {
            op: FilterLogic::And,
            negate: false,
            children: vec![rule("count", FilterOp::Gte, "not-a-number")],
        };
        assert!(!bad.matches_with(stats_fields, stats_read));
    }

    #[test]
    fn normalization_drops_unknown_fields_overdeep_groups_and_caps_values() {
        let value = serde_json::json!({
            "op": "or",
            "children": [
                { "kind": "rule", "field": "name", "op": "contains", "value": "Engine" },
                { "kind": "rule", "field": "count", "op": "gte", "value": "10" },
                { "kind": "rule", "field": "name", "op": "gt", "value": "1" },
                { "kind": "group", "op": "and", "children": [
                    { "kind": "rule", "field": "id", "op": "equals", "value": "0x100" }
                ]},
                { "kind": "rule", "field": "nope", "op": "equals", "value": "x" }
            ]
        });
        let filter = normalize_filter(&value, FilterScope::Message);
        assert_eq!(filter.op, FilterLogic::Or);
        assert_eq!(filter.rule_count(), 2);
        let limit = "x".repeat(500);
        let long = serde_json::json!({
            "op": "and",
            "children": [{ "kind": "rule", "field": "name", "op": "contains", "value": limit }]
        });
        let filter = normalize_filter(&long, FilterScope::Message);
        let FilterNode::Rule { value, .. } = &filter.children[0] else {
            panic!("rule kept");
        };
        assert_eq!(value.chars().count(), MAX_VALUE_CHARS);

        let deepest = serde_json::json!({
            "op": "and",
            "children": [
                { "kind": "group", "children": [
                    { "kind": "group", "children": [
                        { "kind": "group", "children": [
                            { "kind": "rule", "field": "name", "op": "contains", "value": "deep" }
                        ]}
                    ]}
                ]}
            ]
        });
        let filter = normalize_filter(&deepest, FilterScope::Message);
        assert_eq!(
            filter.rule_count(),
            1,
            "rules inside depth-three group survive"
        );
        let overdeep = serde_json::json!({
            "op": "and",
            "children": [
                { "kind": "group", "children": [
                    { "kind": "group", "children": [
                        { "kind": "group", "children": [
                            { "kind": "group", "children": [
                                { "kind": "rule", "field": "name", "op": "contains", "value": "deep" }
                            ]}
                        ]}
                    ]}
                ]}
            ]
        });
        let filter = normalize_filter(&overdeep, FilterScope::Message);
        assert_eq!(filter.rule_count(), 0, "groups past depth 3 are dropped");
    }

    #[test]
    fn filter_modal_edits_nested_tree_and_values() {
        let key = PanelKey {
            kind: PanelKind::Trace,
            id: 1,
        };
        let mut modal = FilterModal::new(key, FilterScope::Trace, FilterGroup::new());
        modal.add_rule(&[]);
        modal.add_group(&[]);
        modal.add_rule(&[1]);
        modal.add_group(&[1]);
        assert_eq!(modal.draft.children.len(), 2);
        modal.cycle_logic(&[1]);
        modal.toggle_negate(&[1]);
        modal.cycle_field(&[1, 0]);
        modal.cycle_op(&[1, 0]);
        modal.start_value_input(&[1, 0]);
        modal
            .value_input
            .as_mut()
            .expect("value input")
            .1
            .set_text("0x100");
        modal.value_input_changed();
        modal.commit_value_input();
        let FilterNode::Group {
            op,
            negate,
            children,
        } = &modal.draft.children[1]
        else {
            panic!("nested group");
        };
        assert_eq!(*op, FilterLogic::Or);
        assert!(*negate);
        let FilterNode::Rule { value, .. } = &children[0] else {
            panic!("nested rule");
        };
        assert_eq!(value, "0x100");
        let applied = modal.apply_draft();
        assert_eq!(applied.rule_count(), 1, "blank root rule is ignored");
        modal.remove(&[1]);
        assert_eq!(modal.draft.children.len(), 1);
    }
}
