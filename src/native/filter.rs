//! Shared AND/OR/NOT filter tree for the observation panels.
//!
//! The grammar and evaluation are shared by every observation panel: numeric
//! fields compare as numbers, text fields compare case-insensitively, blank
//! rules and empty groups are ignored, and a pruned tree is always a group. Each panel maps
//! its own row projection onto the field names declared by its [`FilterScope`].

use super::app::{PanelKey, PanelKind};
use super::model::{ChartSeries, MessageRow, StateRowView, StatsRow, TraceRow, ValueCard};
use canvat::{ScrollState, TextInputState};

pub(super) use crate::observation::{
    FilterGroup, FilterLogic, FilterNode, FilterOp, FilterScope, MAX_GROUP_DEPTH, SavedFilter,
    normalize_filter, normalize_library, op_allowed, ops_for,
};

pub(super) fn panel_scope(kind: PanelKind) -> Option<FilterScope> {
    match kind {
        PanelKind::Trace => Some(FilterScope::Trace),
        PanelKind::Messages => Some(FilterScope::Message),
        PanelKind::Statistics => Some(FilterScope::Stats),
        PanelKind::Graphic | PanelKind::Values | PanelKind::State => Some(FilterScope::Signal),
        _ => None,
    }
}

pub(super) fn scope_label(scope: FilterScope) -> &'static str {
    match scope {
        FilterScope::Signal => "信号",
        FilterScope::Message => "报文",
        FilterScope::Stats => "报文统计",
        FilterScope::Trace => "报文列表",
    }
}

pub(super) fn logic_label(logic: FilterLogic) -> &'static str {
    match logic {
        FilterLogic::And => "且",
        FilterLogic::Or => "或",
    }
}

pub(super) fn op_label(op: FilterOp) -> &'static str {
    match op {
        FilterOp::Contains => "包含",
        FilterOp::NotContains => "不包含",
        FilterOp::Equals => "等于",
        FilterOp::NotEquals => "不等于",
        FilterOp::Gte => "≥",
        FilterOp::Lte => "≤",
        FilterOp::Gt => ">",
        FilterOp::Lt => "<",
    }
}

pub(super) fn field_label(scope: FilterScope, key: &str) -> &'static str {
    match (scope, key) {
        (FilterScope::Signal, "signal") => "信号",
        (FilterScope::Signal, "label") => "标签",
        (FilterScope::Signal, "bus") => "总线",
        (FilterScope::Signal, "frame") => "帧",
        (FilterScope::Signal, "path") => "帧 / PDU",
        (FilterScope::Signal, "unit") => "单位",
        (FilterScope::Message, "name") => "名称",
        (FilterScope::Message, "id") => "ID",
        (FilterScope::Message, "kind") => "类型",
        (FilterScope::Message, "data") => "数据",
        (FilterScope::Stats, "label") => "标签",
        (FilterScope::Stats, "bus") => "总线",
        (FilterScope::Stats, "count") => "次数",
        (FilterScope::Stats, "avgMs") => "平均周期 (ms)",
        (FilterScope::Stats, "jitterMs") => "抖动 (ms)",
        (FilterScope::Stats, "len") => "长度",
        (FilterScope::Trace, "direction") => "方向 (Rx/Tx)",
        (FilterScope::Trace, "name") => "名称",
        (FilterScope::Trace, "id") => "ID",
        (FilterScope::Trace, "data") => "数据",
        (FilterScope::Trace, "kind") => "类型",
        (FilterScope::Trace, "decoded") => "已解码 (是/否)",
        (FilterScope::Trace, "time") => "时间 (s)",
        _ => "字段",
    }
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
    LogicMenu(FilterPath),
    SetLogic(FilterPath, FilterLogic),
    FieldMenu(FilterPath),
    SetField(FilterPath, String),
    OpMenu(FilterPath),
    SetOp(FilterPath, FilterOp),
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

    pub(super) fn set_logic(&mut self, group: &[usize], logic: FilterLogic) {
        if let Some((op, _, _)) = group_parts_mut(&mut self.draft, group) {
            *op = logic;
        }
    }

    pub(super) fn set_field(&mut self, path: &[usize], key: &str) {
        let fields = self.scope.fields();
        let Some(spec) = fields.iter().find(|spec| spec.key == key) else {
            return;
        };
        let Some(node) = node_mut(&mut self.draft, path) else {
            return;
        };
        let FilterNode::Rule { field, op, .. } = node else {
            return;
        };
        *field = spec.key.to_string();
        if !op_allowed(*op, spec.numeric) {
            *op = ops_for(spec.numeric)[0];
        }
    }

    pub(super) fn set_op(&mut self, path: &[usize], op: FilterOp) {
        let fields = self.scope.fields();
        let Some(node) = node_mut(&mut self.draft, path) else {
            return;
        };
        let FilterNode::Rule {
            field, op: current, ..
        } = node
        else {
            return;
        };
        let numeric = fields
            .iter()
            .find(|spec| spec.key == *field)
            .is_some_and(|spec| spec.numeric);
        if op_allowed(op, numeric) {
            *current = op;
        }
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
        assert_eq!(value.chars().count(), crate::observation::MAX_VALUE_CHARS);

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
        modal.set_logic(&[1], FilterLogic::Or);
        modal.toggle_negate(&[1]);
        modal.set_field(&[1, 0], "path");
        modal.set_op(&[1, 0], FilterOp::Equals);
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
