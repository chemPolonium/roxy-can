//! Declarative observation model: unified filter semantics, filter trees,
//! frame/address filter parsing, and an incremental validation plan.
//!
//! The AST and field scopes are shared by every observation panel; Frame
//! filters (bus/ID/direction/frame kind) and Signal filters (signal/derived
//! conditions) are explicitly typed so recorder/input filters and panel
//! expression filters share parsing and validation without becoming the same
//! runtime mechanism.

use serde::{Deserialize, Serialize};

pub(crate) const MAX_GROUP_DEPTH: usize = 3;
const MAX_CHILDREN: usize = 32;
const MAX_NODES: usize = MAX_CHILDREN * 2;
pub(crate) const MAX_VALUE_CHARS: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FilterLogic {
    #[default]
    And,
    Or,
}

impl FilterLogic {
    pub(crate) fn label(self) -> &'static str {
        match self {
            FilterLogic::And => "AND",
            FilterLogic::Or => "OR",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum FilterOp {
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
    pub(crate) fn label(self) -> &'static str {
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

pub(crate) fn ops_for(numeric: bool) -> &'static [FilterOp] {
    if numeric { &NUMBER_OPS } else { &TEXT_OPS }
}

pub(crate) fn op_allowed(op: FilterOp, numeric: bool) -> bool {
    ops_for(numeric).contains(&op)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum FilterNode {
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
pub(crate) struct FilterGroup {
    #[serde(default)]
    pub op: FilterLogic,
    #[serde(default)]
    pub negate: bool,
    #[serde(default)]
    pub children: Vec<FilterNode>,
}

impl FilterGroup {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn is_active(&self) -> bool {
        self.rule_count() > 0
    }

    pub(crate) fn rule_count(&self) -> usize {
        self.prune().children.iter().map(count_rules).sum()
    }

    pub(crate) fn prune(&self) -> FilterGroup {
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

    pub(crate) fn matches_with<F>(&self, fields: &[FilterFieldSpec], read: F) -> bool
    where
        F: Fn(&str) -> String,
    {
        let active = self.prune();
        if active.children.is_empty() {
            return true;
        }
        matches_parts(active.op, active.negate, &active.children, fields, &read)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FilterFieldSpec {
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
pub(crate) enum FilterScope {
    Signal,
    Message,
    Stats,
    Trace,
}

impl FilterScope {
    pub(crate) fn label(self) -> &'static str {
        match self {
            FilterScope::Signal => "Signal",
            FilterScope::Message => "Message",
            FilterScope::Stats => "Message stats",
            FilterScope::Trace => "Trace",
        }
    }

    pub(crate) fn fields(self) -> &'static [FilterFieldSpec] {
        match self {
            FilterScope::Signal => &SIGNAL_FIELDS,
            FilterScope::Message => &MESSAGE_FIELDS,
            FilterScope::Stats => &STATS_FIELDS,
            FilterScope::Trace => &TRACE_FIELDS,
        }
    }

    pub(crate) fn field(self, key: &str) -> Option<&'static FilterFieldSpec> {
        self.fields().iter().find(|field| field.key == key)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SavedFilter {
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

pub(crate) fn normalize_filter(value: &serde_json::Value, scope: FilterScope) -> FilterGroup {
    let Some(entry) = value.as_object() else {
        return FilterGroup::default();
    };
    // The persisted root omits `kind`, while nested nodes always carry it;
    // a bare group object uses `op`/`negate`/`children`.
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

pub(crate) fn normalize_library(value: &serde_json::Value) -> Vec<SavedFilter> {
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
// Explicit Family + expression validation
// ---------------------------------------------------------------------------

/// Semantic family of a filter expression. Frame filters select wire traffic
/// (bus/id/direction/frame kind); Signal filters select decoded/computed
/// values; Metric filters select aggregate statistics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FilterFamily {
    Frame,
    Signal,
    Metric,
}

impl FilterFamily {
    pub(crate) fn label(self) -> &'static str {
        match self {
            FilterFamily::Frame => "Frame",
            FilterFamily::Signal => "Signal",
            FilterFamily::Metric => "Metric",
        }
    }
}

impl FilterScope {
    pub(crate) fn family(self) -> FilterFamily {
        match self {
            FilterScope::Trace | FilterScope::Message => FilterFamily::Frame,
            FilterScope::Signal => FilterFamily::Signal,
            FilterScope::Stats => FilterFamily::Metric,
        }
    }
}

fn validate_filter_node(
    node: &FilterNode,
    scope: FilterScope,
    depth: usize,
    issues: &mut Vec<String>,
) {
    match node {
        FilterNode::Rule { field, op, value } => {
            let Some(spec) = scope.field(field) else {
                issues.push(format!(
                    "{} filter: unknown field \"{field}\"",
                    scope.family().label()
                ));
                return;
            };
            if !op_allowed(*op, spec.numeric) {
                issues.push(format!(
                    "{} filter: operator \"{}\" is not valid for {}",
                    scope.family().label(),
                    op.label(),
                    spec.label
                ));
                return;
            }
            if spec.numeric
                && !matches!(op, FilterOp::Contains | FilterOp::NotContains)
                && !value.trim().is_empty()
            {
                let parsed = value.trim().parse::<f64>();
                if !parsed.is_ok_and(|number| number.is_finite()) {
                    issues.push(format!(
                        "{} filter: {} requires a number, got \"{}\"",
                        scope.family().label(),
                        spec.label,
                        value.trim()
                    ));
                }
            }
        }
        FilterNode::Group { children, .. } => {
            if depth > MAX_GROUP_DEPTH {
                issues.push(format!(
                    "{} filter: groups nest deeper than {MAX_GROUP_DEPTH}",
                    scope.family().label()
                ));
                return;
            }
            if children.len() > MAX_CHILDREN {
                issues.push(format!(
                    "{} filter: group has more than {MAX_CHILDREN} conditions",
                    scope.family().label()
                ));
            }
            for child in children {
                validate_filter_node(child, scope, depth + 1, issues);
            }
        }
    }
}

impl FilterGroup {
    /// Validate this expression against a scope's fields and operators.
    /// Empty rules/groups are allowed (they are ignored by pruning).
    pub(crate) fn validate(&self, scope: FilterScope) -> Vec<String> {
        let mut issues = Vec::new();
        if self.children.len() > MAX_CHILDREN {
            issues.push(format!(
                "{} filter: group has more than {MAX_CHILDREN} conditions",
                scope.family().label()
            ));
        }
        for child in &self.children {
            validate_filter_node(child, scope, 1, &mut issues);
        }
        issues
    }
}

// ---------------------------------------------------------------------------
// Frame/address filter text (Measurement Input / Recorder filters)
// ---------------------------------------------------------------------------

/// One parsed token of a frame/address whitelist: `CAN1:100x`, `FR0:13`,
/// `ETH0:0800[:vlan=100:src=...:dst=...:len=4]` or a bare CAN id (`100`,
/// `3F4x`). An empty token list matches every frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameFilterToken {
    Can {
        channel: Option<u8>,
        id: u32,
        ext: bool,
    },
    Fr {
        bus: u8,
        slot: u16,
    },
    Eth(crate::recorder::EthFilterEntry),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameFilter {
    pub tokens: Vec<FrameFilterToken>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParsedFrameFilter {
    pub filter: FrameFilter,
    pub issues: Vec<String>,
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

fn parse_eth_mac(text: &str) -> Option<[u8; 6]> {
    let digits: Vec<char> = text.chars().filter(|ch| *ch != ':' && *ch != '-').collect();
    if digits.len() != 12 || !digits.iter().all(char::is_ascii_hexdigit) {
        return None;
    }
    let mut out = [0u8; 6];
    for (index, slot) in out.iter_mut().enumerate() {
        let pair: String = digits[index * 2..index * 2 + 2].iter().collect();
        *slot = u8::from_str_radix(&pair, 16).ok()?;
    }
    Some(out)
}

fn parse_eth_ethertype(text: &str) -> Option<Option<u16>> {
    if text == "*" {
        return Some(None);
    }
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(digits, 16).ok().map(Some)
}

fn parse_eth_vlan(text: &str) -> Option<crate::recorder::EthVlanMatch> {
    use crate::recorder::EthVlanMatch;
    if matches!(text, "none" | "untagged" | "-") {
        return Some(EthVlanMatch::Untagged);
    }
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    let radix = if digits.len() == text.len() { 10 } else { 16 };
    u16::from_str_radix(digits, radix)
        .ok()
        .map(EthVlanMatch::Id)
}

fn parse_eth_filter(token: &str, rest: &str) -> Result<crate::recorder::EthFilterEntry, String> {
    use crate::recorder::EthFilterEntry;
    let segments: Vec<&str> = rest.split(':').collect();
    if segments.len() < 2 {
        return Err(format!(
            "invalid Ethernet filter \"{token}\" (expected ETH0:0800[:vlan=100:src=...:dst=...:len=64])"
        ));
    }
    let bus = segments[0]
        .parse::<u8>()
        .map_err(|_| format!("invalid Ethernet bus in \"{token}\" (expected ETH0:0800)"))?;
    let ethertype = parse_eth_ethertype(segments[1]).ok_or_else(|| {
        format!("invalid Ethernet ethertype in \"{token}\" (expected hex like 0800 or *)")
    })?;
    let mut entry = EthFilterEntry {
        bus,
        ethertype,
        vlan: None,
        src: None,
        dst: None,
        len: None,
    };
    for segment in &segments[2..] {
        if segment.is_empty() {
            return Err(format!("empty Ethernet field in \"{token}\""));
        }
        let Some((key, value)) = segment.split_once('=') else {
            return Err(format!(
                "invalid Ethernet field \"{segment}\" in \"{token}\" (expected vlan=/src=/dst=/len=)"
            ));
        };
        match key {
            "vlan" if entry.vlan.is_none() => {
                entry.vlan =
                    Some(parse_eth_vlan(value).ok_or_else(|| {
                        format!("invalid Ethernet VLAN \"{value}\" in \"{token}\"")
                    })?);
            }
            "src" if entry.src.is_none() => {
                entry.src = Some(parse_eth_mac(value).ok_or_else(|| {
                    format!(
                        "invalid Ethernet source MAC \"{value}\" in \"{token}\" (expected 12 hex digits)"
                    )
                })?);
            }
            "dst" if entry.dst.is_none() => {
                entry.dst = Some(parse_eth_mac(value).ok_or_else(|| {
                    format!(
                        "invalid Ethernet destination MAC \"{value}\" in \"{token}\" (expected 12 hex digits)"
                    )
                })?);
            }
            "len" if entry.len.is_none() => {
                let len = value
                    .parse::<usize>()
                    .ok()
                    .filter(|len| *len <= 65_535)
                    .ok_or_else(|| {
                        format!("invalid Ethernet payload length \"{value}\" in \"{token}\"")
                    })?;
                entry.len = Some(len);
            }
            "vlan" | "src" | "dst" | "len" => {
                return Err(format!("duplicate Ethernet field \"{key}\" in \"{token}\""));
            }
            _ => {
                return Err(format!(
                    "unknown Ethernet field \"{key}\" in \"{token}\" (known: vlan src dst len)"
                ));
            }
        }
    }
    Ok(entry)
}

/// Parse the shared frame/address filter text used by Measurement Input
/// filters and Recorder modules (CAN id/channel, FR slot and Ethernet flow
/// tokens). Valid tokens are collected; malformed tokens are reported as
/// issues instead of silently disappearing.
pub(crate) fn parse_frame_filter_text(text: &str) -> ParsedFrameFilter {
    let mut parsed = ParsedFrameFilter::default();
    for raw in text.split([',', ';', ' ', '\t', '\n', '\r']) {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("fr") {
            let Some((bus, slot)) = rest.split_once(':') else {
                parsed
                    .issues
                    .push(format!("invalid FR slot \"{token}\" (expected FR0:13)"));
                continue;
            };
            match (bus.parse::<u8>(), slot.parse::<u16>()) {
                (Ok(bus), Ok(slot)) => parsed
                    .filter
                    .tokens
                    .push(FrameFilterToken::Fr { bus, slot }),
                _ => parsed
                    .issues
                    .push(format!("invalid FR slot \"{token}\" (expected FR0:13)")),
            }
            continue;
        }
        if let Some(rest) = lower.strip_prefix("eth") {
            match parse_eth_filter(token, rest) {
                Ok(entry) => parsed.filter.tokens.push(FrameFilterToken::Eth(entry)),
                Err(message) => parsed.issues.push(message),
            }
            continue;
        }
        if let Some(rest) = lower.strip_prefix("can") {
            let Some((channel, id)) = rest.split_once(':') else {
                parsed.issues.push(format!(
                    "invalid CAN filter \"{token}\" (expected CAN1:3F4x)"
                ));
                continue;
            };
            let Ok(channel) = channel.parse::<u8>() else {
                parsed
                    .issues
                    .push(format!("invalid CAN channel in \"{token}\""));
                continue;
            };
            let Some((id, ext)) = parse_filter_id(id) else {
                parsed.issues.push(format!("invalid CAN id in \"{token}\""));
                continue;
            };
            parsed.filter.tokens.push(FrameFilterToken::Can {
                channel: Some(channel.saturating_sub(1)),
                id,
                ext,
            });
            continue;
        }
        if let Some((id, ext)) = parse_filter_id(&lower) {
            parsed.filter.tokens.push(FrameFilterToken::Can {
                channel: None,
                id,
                ext,
            });
        } else {
            parsed.issues.push(format!(
                "invalid filter token \"{token}\" (expected CAN id / CAN1:ID / FR0:13)"
            ));
        }
    }
    parsed
}

impl FrameFilter {
    pub(crate) fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    pub(crate) fn matches_can(&self, channel: u8, id: u32, extended: bool) -> bool {
        self.tokens.is_empty()
            || self.tokens.iter().any(|token| {
                matches!(
                    *token,
                    FrameFilterToken::Can { channel: ch, id: token_id, ext }
                        if token_id == id && ext == extended && ch.is_none_or(|ch| ch == channel)
                )
            })
    }

    pub(crate) fn matches_fr(&self, bus: u8, slot: u16) -> bool {
        self.tokens.is_empty()
            || self
                .tokens
                .iter()
                .any(|token| matches!(*token, FrameFilterToken::Fr { bus: b, slot: s } if b == bus && s == slot))
    }

    pub(crate) fn matches_eth(&self, flow: &crate::aggregate::EthFlowKey) -> bool {
        self.tokens.is_empty()
            || self.tokens.iter().any(|token| match *token {
                FrameFilterToken::Eth(entry) => entry.matches_flow(
                    flow.bus,
                    flow.vlan,
                    flow.src,
                    flow.dst,
                    flow.ethertype,
                    flow.len,
                ),
                _ => false,
            })
    }

    pub(crate) fn to_record_filter(&self) -> crate::recorder::RecordFilter {
        let mut out = crate::recorder::RecordFilter::default();
        for token in &self.tokens {
            match *token {
                FrameFilterToken::Can { channel, id, ext } => out.can.push((channel, id, ext)),
                FrameFilterToken::Fr { bus, slot } => out.fr.push((bus, slot)),
                FrameFilterToken::Eth(entry) => out.eth.push(entry),
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Filter tree (nested branch inheritance/assignment layer)
// ---------------------------------------------------------------------------

fn filter_enabled_default() -> bool {
    true
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, Default)]
pub(crate) struct ObservationFilter {
    pub id: String,
    pub name: String,
    pub text: String,
    #[serde(default = "filter_enabled_default")]
    pub enabled: bool,
    /// Parent filter id for a nested filter; `None` is a root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// Walks a filter's ancestors from the root down to the filter itself.
pub(crate) fn filter_chain<'a>(
    filters: &'a [ObservationFilter],
    id: &str,
) -> Vec<&'a ObservationFilter> {
    let mut chain = Vec::new();
    let mut current = Some(id.to_string());
    let mut guard = 0usize;
    while let Some(want) = current {
        let Some(filter) = filters.iter().find(|filter| filter.id == want) else {
            break;
        };
        chain.push(filter);
        guard += 1;
        if guard > filters.len() {
            break;
        }
        current = filter.parent.clone();
    }
    chain.reverse();
    chain
}

pub(crate) fn filter_exists(filters: &[ObservationFilter], id: &str) -> bool {
    filters.iter().any(|filter| filter.id == id)
}

/// Whether `candidate` is `filter_id` itself or one of its descendants.
pub(crate) fn filter_in_branch(
    filters: &[ObservationFilter],
    filter_id: &str,
    candidate: &str,
) -> bool {
    if filter_id == candidate {
        return true;
    }
    if !filter_exists(filters, candidate) {
        return false;
    }
    filter_chain(filters, candidate)
        .iter()
        .any(|filter| filter.id == filter_id)
}

/// Drops missing parents and breaks cycles in a loaded filter list.
pub(crate) fn sanitize_filters(filters: &mut [ObservationFilter]) {
    let len = filters.len();
    for index in 0..len {
        let id = filters[index].id.clone();
        if filters[index].parent.as_deref() == Some(id.as_str()) {
            filters[index].parent = None;
            continue;
        }
        let mut current = filters[index].parent.clone();
        let mut seen = std::collections::HashSet::from([id]);
        while let Some(parent) = current {
            if !seen.insert(parent.clone()) {
                filters[index].parent = None;
                break;
            }
            match filters.iter().find(|filter| filter.id == parent) {
                Some(found) => current = found.parent.clone(),
                None => {
                    filters[index].parent = None;
                    break;
                }
            }
        }
    }
}

/// Filters in display order (depth-first through the nested tree), paired
/// with their depth.
pub(crate) fn filter_tree_order(filters: &[ObservationFilter]) -> Vec<(String, usize)> {
    fn visit(
        filters: &[ObservationFilter],
        parent: Option<&str>,
        depth: usize,
        visited: &mut std::collections::HashSet<String>,
        out: &mut Vec<(String, usize)>,
    ) {
        for filter in filters {
            if filter.parent.as_deref() != parent || !visited.insert(filter.id.clone()) {
                continue;
            }
            out.push((filter.id.clone(), depth));
            visit(filters, Some(&filter.id), depth + 1, visited, out);
        }
    }
    let mut out = Vec::with_capacity(filters.len());
    let mut visited = std::collections::HashSet::new();
    visit(filters, None, 0, &mut visited, &mut out);
    for filter in filters {
        if visited.insert(filter.id.clone()) {
            out.push((filter.id.clone(), 0));
        }
    }
    out
}

pub(crate) fn filter_path_name(filters: &[ObservationFilter], id: &str) -> String {
    let chain = filter_chain(filters, id);
    if chain.is_empty() {
        return id.to_string();
    }
    chain
        .iter()
        .map(|filter| {
            if filter.name.trim().is_empty() {
                filter.id.as_str()
            } else {
                filter.name.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

/// Joins the non-empty filter texts along a branch, for display and for the
/// recorder module's source-text field.
pub(crate) fn filter_branch_text(filters: &[ObservationFilter], id: &str) -> String {
    filter_chain(filters, id)
        .iter()
        .map(|filter| filter.text.trim())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" & ")
}

pub(crate) fn filter_branch_enabled(filters: &[ObservationFilter], id: &str) -> bool {
    filter_chain(filters, id)
        .iter()
        .all(|filter| filter.enabled)
}

// ---------------------------------------------------------------------------
// Incremental observation plan (compile + validate; no per-frame runtime graph)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObservationSeverity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ObservationIssue {
    pub severity: ObservationSeverity,
    pub scope: String,
    pub message: String,
}

impl ObservationIssue {
    pub(crate) fn text(&self) -> String {
        format!("{}: {}", self.scope, self.message)
    }
}

/// One panel/recorder consumer in the observation plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ObservationConsumer {
    pub key: String,
    pub label: String,
    pub filter: Option<String>,
    pub disconnected: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ObservationExpressionFilter {
    pub label: String,
    pub scope: FilterScope,
    pub filter: FilterGroup,
}

#[derive(Clone, Debug)]
pub(crate) struct ObservationQuery {
    pub label: String,
    pub scope: FilterScope,
    pub query: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ObservationRecorderText {
    pub label: String,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ObservationConfig {
    pub filters: Vec<ObservationFilter>,
    pub consumers: Vec<ObservationConsumer>,
    pub panel_filters: Vec<ObservationExpressionFilter>,
    pub panel_queries: Vec<ObservationQuery>,
    pub recorder_texts: Vec<ObservationRecorderText>,
    pub derived: Vec<crate::derived::DerivedDef>,
    pub triggers: Vec<crate::trigger::Trigger>,
    pub sysvars: Vec<String>,
    pub recorder_ids: Vec<u32>,
    pub generator_can: Vec<(u8, u32)>,
    pub generator_fr: Vec<(u8, u16)>,
}

/// Validate the quick-query syntax shared by the panel search row. Only the
/// trace query has field prefixes; other scopes are plain substring searches.
pub(crate) fn validate_quick_query(scope: FilterScope, query: &str) -> Vec<String> {
    if scope != FilterScope::Trace || query.trim().is_empty() {
        return Vec::new();
    }
    let mut issues = Vec::new();
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in query.chars() {
        if ch == '"' {
            quoted = !quoted;
        } else if ch.is_whitespace() && !quoted {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if quoted {
        issues.push("quick query has an unterminated quote".to_string());
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    for token in tokens {
        let body = token.strip_prefix('-').unwrap_or(&token);
        let Some((field, value)) = body.split_once(':') else {
            continue;
        };
        if field.is_empty() {
            continue;
        }
        let field_lower = field.to_ascii_lowercase();
        let value = value.trim();
        match field_lower.as_str() {
            "id" => {
                let digits = value
                    .strip_prefix("0x")
                    .or_else(|| value.strip_prefix("0X"))
                    .unwrap_or(value);
                if digits.is_empty()
                    || !digits.chars().all(|ch| ch.is_ascii_hexdigit())
                    || u32::from_str_radix(digits, 16).is_err()
                {
                    issues.push(format!("quick query id: expects a hex id, got \"{value}\""));
                }
            }
            "bus" => {
                if !value.is_empty()
                    && value.chars().all(|ch| ch.is_ascii_digit())
                    && value.parse::<u16>().is_err()
                {
                    issues.push(format!(
                        "quick query bus: value \"{value}\" is out of range"
                    ));
                }
            }
            "dir" => {
                if !value.is_empty()
                    && !value.eq_ignore_ascii_case("rx")
                    && !value.eq_ignore_ascii_case("tx")
                {
                    issues.push(format!(
                        "quick query dir: expects Rx or Tx, got \"{value}\""
                    ));
                }
            }
            "name" | "addr" | "data" | "kind" => {}
            _ => issues.push(format!(
                "quick query: unknown field \"{field}\" (known: id name data dir bus addr kind)"
            )),
        }
    }
    issues
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub(crate) struct CompiledFilter {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// One OR-list per non-empty filter level on the root→filter chain; the
    /// levels combine with AND.
    pub groups: Vec<FrameFilter>,
    pub consumers: usize,
}

#[allow(dead_code)]
impl CompiledFilter {
    pub(crate) fn matches_can(&self, channel: u8, id: u32, extended: bool) -> bool {
        self.groups
            .iter()
            .all(|group| group.matches_can(channel, id, extended))
    }

    pub(crate) fn matches_fr(&self, bus: u8, slot: u16) -> bool {
        self.groups.iter().all(|group| group.matches_fr(bus, slot))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ObservationPlan {
    pub issues: Vec<ObservationIssue>,
    pub filters: Vec<CompiledFilter>,
    pub consumer_count: usize,
}

fn push_issue(
    issues: &mut Vec<ObservationIssue>,
    severity: ObservationSeverity,
    scope: String,
    message: String,
) {
    issues.push(ObservationIssue {
        severity,
        scope,
        message,
    });
}

impl ObservationPlan {
    pub(crate) fn errors(&self) -> usize {
        self.issues
            .iter()
            .filter(|issue| issue.severity == ObservationSeverity::Error)
            .count()
    }

    pub(crate) fn warnings(&self) -> usize {
        self.issues
            .iter()
            .filter(|issue| issue.severity == ObservationSeverity::Warning)
            .count()
    }

    pub(crate) fn has_issues(&self) -> bool {
        !self.issues.is_empty()
    }

    /// Compile the declarative observation configuration into a read-only
    /// validation plan. Runtime hot paths continue to use the existing
    /// subscriptions, `DecodePlan`, and `FrameQueue`.
    pub(crate) fn compile(config: &ObservationConfig) -> Self {
        let mut plan = ObservationPlan {
            issues: Vec::new(),
            filters: Vec::new(),
            consumer_count: config.consumers.len(),
        };

        // Filter tree: duplicate ids, missing parents, cycles, filter text.
        let mut seen_ids = std::collections::HashSet::new();
        let mut invalid_filters = std::collections::HashSet::new();
        for filter in &config.filters {
            let scope = filter_scope_label(filter);
            if !seen_ids.insert(filter.id.clone()) {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    scope.clone(),
                    format!("duplicate filter id \"{}\"", filter.id),
                );
            }
            let mut chain_seen = std::collections::HashSet::from([filter.id.clone()]);
            let mut current = filter.parent.clone();
            while let Some(parent) = current {
                if !filter_exists(&config.filters, &parent) {
                    push_issue(
                        &mut plan.issues,
                        ObservationSeverity::Error,
                        scope.clone(),
                        format!("parent filter \"{parent}\" not found"),
                    );
                    invalid_filters.insert(filter.id.clone());
                    break;
                }
                if !chain_seen.insert(parent.clone()) {
                    push_issue(
                        &mut plan.issues,
                        ObservationSeverity::Error,
                        scope.clone(),
                        "filter nesting contains a cycle".to_string(),
                    );
                    invalid_filters.insert(filter.id.clone());
                    break;
                }
                current = config
                    .filters
                    .iter()
                    .find(|candidate| candidate.id == parent)
                    .and_then(|candidate| candidate.parent.clone());
            }
            let parsed = parse_frame_filter_text(&filter.text);
            for issue in parsed.issues {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    scope.clone(),
                    issue,
                );
            }
        }
        let mut usage = std::collections::HashMap::<String, usize>::new();
        for consumer in &config.consumers {
            let Some(filter_id) = consumer.filter.as_deref() else {
                continue;
            };
            if !filter_exists(&config.filters, filter_id) {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    consumer.label.clone(),
                    format!("assigned filter \"{filter_id}\" not found"),
                );
                continue;
            }
            let chain = filter_chain(&config.filters, filter_id);
            let mut seen = std::collections::HashSet::new();
            for filter in chain {
                if seen.insert(filter.id.clone()) {
                    *usage.entry(filter.id.clone()).or_default() += 1;
                }
            }
        }
        for filter in &config.filters {
            let chain = filter_chain(&config.filters, &filter.id);
            let groups = chain
                .iter()
                .map(|candidate| parse_frame_filter_text(&candidate.text).filter)
                .filter(|group| !group.is_empty())
                .collect::<Vec<_>>();
            let consumers = usage.get(&filter.id).copied().unwrap_or(0);
            if consumers == 0 && !invalid_filters.contains(&filter.id) {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Warning,
                    filter_scope_label(filter),
                    "no panels or recorders use this filter".to_string(),
                );
            }
            plan.filters.push(CompiledFilter {
                id: filter.id.clone(),
                name: filter.name.clone(),
                enabled: filter_branch_enabled(&config.filters, &filter.id),
                groups,
                consumers,
            });
        }

        for filter in &config.panel_filters {
            for issue in filter.filter.validate(filter.scope) {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    filter.label.clone(),
                    issue,
                );
            }
        }
        for query in &config.panel_queries {
            for issue in validate_quick_query(query.scope, &query.query) {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Warning,
                    query.label.clone(),
                    issue,
                );
            }
        }
        for recorder in &config.recorder_texts {
            let parsed = parse_frame_filter_text(&recorder.text);
            for issue in parsed.issues {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    recorder.label.clone(),
                    issue,
                );
            }
        }

        // Derived channels: parse errors, invalid pinned keys, dependency cycles.
        let mut derived_ids = std::collections::HashSet::new();
        let derived_id_set: std::collections::HashSet<String> =
            config.derived.iter().map(|def| def.id.clone()).collect();
        let mut derived_names = std::collections::HashMap::<String, String>::new();
        for (index, def) in config.derived.iter().enumerate() {
            let scope = format!(
                "Computed \"{}\"",
                if def.name.trim().is_empty() {
                    &def.id
                } else {
                    &def.name
                }
            );
            if !derived_ids.insert(def.id.clone()) {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    scope.clone(),
                    format!("duplicate id \"{}\"", def.id),
                );
            }
            derived_names.insert(def.name.clone(), def.id.clone());
            if let Err(message) = crate::derived::parse(&def.expression) {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    scope.clone(),
                    message,
                );
            }
            for source in &def.sources {
                if crate::observe::SigKey::from_text(&source.key).is_none() {
                    push_issue(
                        &mut plan.issues,
                        ObservationSeverity::Error,
                        scope.clone(),
                        format!("pinned reference \"{}\" is invalid", source.key),
                    );
                }
            }
            let _ = index;
        }
        let mut edges: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for def in &config.derived {
            let mut refs = Vec::new();
            for source in &def.sources {
                if let Some(rest) = source.key.strip_prefix("derived:") {
                    let id = rest.split(':').next().unwrap_or("");
                    if derived_id_set.contains(id) {
                        refs.push(id.to_string());
                    }
                }
            }
            if let Ok(expr) = crate::derived::parse(&def.expression) {
                for name in crate::derived::references(&expr) {
                    if let Some(id) = derived_names.get(name)
                        && derived_id_set.contains(id)
                    {
                        refs.push(id.clone());
                    }
                }
            }
            refs.sort();
            refs.dedup();
            edges.insert(def.id.clone(), refs);
        }
        let mut state = std::collections::HashMap::<String, u8>::new();
        let mut reported = std::collections::HashSet::new();
        fn visit_derived(
            id: &str,
            edges: &std::collections::HashMap<String, Vec<String>>,
            defs: &[crate::derived::DerivedDef],
            state: &mut std::collections::HashMap<String, u8>,
            reported: &mut std::collections::HashSet<String>,
            stack: &mut Vec<String>,
            issues: &mut Vec<ObservationIssue>,
        ) {
            let mark = state.get(id).copied().unwrap_or(0);
            if mark == 2 {
                return;
            }
            if mark == 1 {
                let start = stack.iter().position(|entry| entry == id).unwrap_or(0);
                let cycle = stack[start..].join(" → ");
                let reported_id = stack[start].clone();
                if reported.insert(reported_id) {
                    let name = defs
                        .iter()
                        .find(|def| def.id == id)
                        .map(|def| {
                            if def.name.trim().is_empty() {
                                def.id.as_str()
                            } else {
                                def.name.as_str()
                            }
                        })
                        .unwrap_or(id);
                    push_issue(
                        issues,
                        ObservationSeverity::Error,
                        format!("Computed \"{name}\""),
                        format!("dependency cycle: {cycle} → {id}"),
                    );
                }
                return;
            }
            state.insert(id.to_string(), 1);
            stack.push(id.to_string());
            if let Some(children) = edges.get(id) {
                for child in children {
                    visit_derived(child, edges, defs, state, reported, stack, issues);
                }
            }
            stack.pop();
            state.insert(id.to_string(), 2);
        }
        for def in &config.derived {
            let mut stack = Vec::new();
            visit_derived(
                &def.id,
                &edges,
                &config.derived,
                &mut state,
                &mut reported,
                &mut stack,
                &mut plan.issues,
            );
        }

        // Triggers: derived channels, sysvars, recorder targets, generator sends.
        let sysvar_set: std::collections::HashSet<&str> =
            config.sysvars.iter().map(String::as_str).collect();
        let recorder_set: std::collections::HashSet<u32> =
            config.recorder_ids.iter().copied().collect();
        for (index, trigger) in config.triggers.iter().enumerate() {
            let scope = format!("Trigger {}", index + 1);
            if let crate::trigger::TriggerCond::DerivedSignal { id, .. } = &trigger.cond
                && !derived_id_set.contains(id)
            {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    scope.clone(),
                    format!("derived channel \"{id}\" not found"),
                );
            }
            if let crate::trigger::TriggerAction::SetSysVar { key, .. } = &trigger.action
                && !sysvar_set.contains(key.as_str())
            {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    scope.clone(),
                    format!("system variable \"{key}\" is not defined"),
                );
            }
            if trigger.recorder != 0 && !recorder_set.contains(&trigger.recorder) {
                push_issue(
                    &mut plan.issues,
                    ObservationSeverity::Error,
                    scope.clone(),
                    format!("recorder module {} not found", trigger.recorder),
                );
            }
            match &trigger.action {
                crate::trigger::TriggerAction::Send { ch, id }
                    if !config.generator_can.contains(&(*ch, *id)) =>
                {
                    push_issue(
                        &mut plan.issues,
                        ObservationSeverity::Warning,
                        scope.clone(),
                        format!(
                            "generator entry CAN{}:0x{id:X} not found (send is a no-op)",
                            ch + 1
                        ),
                    );
                }
                crate::trigger::TriggerAction::SendFr { bus, slot }
                    if !config.generator_fr.contains(&(*bus, *slot)) =>
                {
                    push_issue(
                        &mut plan.issues,
                        ObservationSeverity::Warning,
                        scope.clone(),
                        format!("generator entry FR{bus} slot {slot} not found (send is a no-op)"),
                    );
                }
                _ => {}
            }
        }
        plan
    }
}

fn filter_scope_label(filter: &ObservationFilter) -> String {
    if filter.name.trim().is_empty() {
        format!("Filter \"{}\"", filter.id)
    } else {
        format!("Filter \"{}\"", filter.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_filter_text_parses_and_reports_invalid_tokens() {
        let parsed = parse_frame_filter_text("100, CAN1:3F4x; FR0:13 nope CANx:1 FR9:z");
        assert_eq!(
            parsed.filter.tokens,
            vec![
                FrameFilterToken::Can {
                    channel: None,
                    id: 0x100,
                    ext: false,
                },
                FrameFilterToken::Can {
                    channel: Some(0),
                    id: 0x3F4,
                    ext: true,
                },
                FrameFilterToken::Fr { bus: 0, slot: 13 },
            ]
        );
        assert_eq!(parsed.issues.len(), 3, "{:?}", parsed.issues);
        assert!(parsed.issues[0].contains("nope"));
        let record = parsed.filter.to_record_filter();
        assert_eq!(record.can[0], (None, 0x100, false));
        assert_eq!(record.can[1], (Some(0), 0x3F4, true));
        assert_eq!(record.fr, vec![(0, 13)]);
        assert!(parsed.filter.matches_can(0, 0x100, false));
        assert!(parsed.filter.matches_fr(0, 13));
        assert!(!parsed.filter.matches_fr(1, 13));
        assert!(parse_frame_filter_text("  ").filter.is_empty());
        assert!(parse_frame_filter_text("  ").issues.is_empty());
    }

    #[test]
    fn eth_filter_tokens_parse_match_full_flows_and_report_errors() {
        use crate::aggregate::EthFlowKey;
        use crate::recorder::{EthFilterEntry, EthVlanMatch};
        let parsed = parse_frame_filter_text(
            "ETH0:0800:vlan=100:src=02-00-00-00-00-01:dst=020000000002:len=4, ETH1:*:vlan=none, ETH2:86DD:bad=1 ETH3:zz ETH4:0800:vlan=x",
        );
        assert_eq!(parsed.issues.len(), 3, "{:?}", parsed.issues);
        assert!(parsed.issues[0].contains("bad"), "{:?}", parsed.issues);
        assert_eq!(
            parsed.filter.tokens,
            vec![
                FrameFilterToken::Eth(EthFilterEntry {
                    bus: 0,
                    ethertype: Some(0x0800),
                    vlan: Some(EthVlanMatch::Id(100)),
                    src: Some([2, 0, 0, 0, 0, 1]),
                    dst: Some([2, 0, 0, 0, 0, 2]),
                    len: Some(4),
                }),
                FrameFilterToken::Eth(EthFilterEntry {
                    bus: 1,
                    ethertype: None,
                    vlan: Some(EthVlanMatch::Untagged),
                    src: None,
                    dst: None,
                    len: None,
                }),
            ]
        );
        let flow = EthFlowKey {
            bus: 0,
            vlan: Some(100),
            dst: [2, 0, 0, 0, 0, 2],
            src: [2, 0, 0, 0, 0, 1],
            ethertype: 0x0800,
            len: 4,
        };
        assert!(parsed.filter.matches_eth(&flow));
        let mut wrong_vlan = flow;
        wrong_vlan.vlan = Some(200);
        assert!(!parsed.filter.matches_eth(&wrong_vlan));
        let untagged = EthFlowKey {
            bus: 1,
            vlan: None,
            ethertype: 0x88B5,
            ..flow
        };
        assert!(parsed.filter.matches_eth(&untagged));
        let record = parsed.filter.to_record_filter();
        assert_eq!(record.eth.len(), 2);
        assert!(record.eth[0].matches_flow(
            flow.bus,
            flow.vlan,
            flow.src,
            flow.dst,
            flow.ethertype,
            flow.len,
        ));
        assert_eq!(record.eth[1].vlan, Some(EthVlanMatch::Untagged));
    }

    #[test]
    fn expression_filters_validate_fields_operators_and_numbers() {
        let group = FilterGroup {
            op: FilterLogic::And,
            negate: false,
            children: vec![
                FilterNode::Rule {
                    field: "count".into(),
                    op: FilterOp::Contains,
                    value: "1".into(),
                },
                FilterNode::Rule {
                    field: "avgMs".into(),
                    op: FilterOp::Gte,
                    value: "abc".into(),
                },
                FilterNode::Rule {
                    field: "nope".into(),
                    op: FilterOp::Equals,
                    value: "1".into(),
                },
            ],
        };
        let issues = group.validate(FilterScope::Stats);
        assert_eq!(issues.len(), 3, "{issues:?}");
        assert_eq!(FilterScope::Trace.family(), FilterFamily::Frame);
        assert_eq!(FilterScope::Signal.family(), FilterFamily::Signal);
        assert_eq!(FilterScope::Stats.family(), FilterFamily::Metric);
        assert!(validate_quick_query(FilterScope::Trace, "id:0x100 bus:0 -tx").is_empty());
        let query_issues = validate_quick_query(FilterScope::Trace, "id:ZZ foo:bar dir:up \"open");
        assert_eq!(query_issues.len(), 4, "{query_issues:?}");
    }

    #[test]
    fn observation_plan_reports_filter_consumer_derived_and_trigger_issues() {
        let filters = vec![
            ObservationFilter {
                id: "a".into(),
                name: "Root".into(),
                text: "100".into(),
                enabled: true,
                parent: None,
            },
            ObservationFilter {
                id: "b".into(),
                name: "Child".into(),
                text: "CAN1:100".into(),
                enabled: true,
                parent: Some("a".into()),
            },
            ObservationFilter {
                id: "bad".into(),
                name: "Bad".into(),
                text: "not-an-id".into(),
                enabled: true,
                parent: Some("missing".into()),
            },
            ObservationFilter {
                id: "unused".into(),
                name: "Unused".into(),
                text: "200".into(),
                enabled: true,
                parent: None,
            },
        ];
        let consumers = vec![
            ObservationConsumer {
                key: "Trace:1".into(),
                label: "Panel Trace \"Trace 1\"".into(),
                filter: Some("b".into()),
                disconnected: false,
            },
            ObservationConsumer {
                key: "Values:1".into(),
                label: "Panel Values \"Values 1\"".into(),
                filter: Some("missing".into()),
                disconnected: false,
            },
            ObservationConsumer {
                key: "Recorder:1".into(),
                label: "Recorder \"Record 1\"".into(),
                filter: None,
                disconnected: false,
            },
        ];
        let derived = vec![
            crate::derived::DerivedDef {
                id: "dx".into(),
                name: "x".into(),
                expression: "[y] + 1".into(),
                ..Default::default()
            },
            crate::derived::DerivedDef {
                id: "dy".into(),
                name: "y".into(),
                expression: "[x] + 1".into(),
                ..Default::default()
            },
            crate::derived::DerivedDef {
                id: "dbad".into(),
                name: "bad".into(),
                expression: "1 +".into(),
                ..Default::default()
            },
        ];
        let mut missing_derived = crate::trigger::Trigger::new(
            crate::trigger::TriggerCond::DerivedSignal {
                id: "missing".into(),
                threshold: 1.0,
                rising: true,
            },
            crate::trigger::TriggerAction::SetSysVar {
                key: "ns::missing".into(),
                value: 1.0,
            },
        );
        missing_derived.recorder = 9;
        let mut missing_generator = crate::trigger::Trigger::new(
            crate::trigger::TriggerCond::IdPresent { ch: 0, id: 0x300 },
            crate::trigger::TriggerAction::Send { ch: 0, id: 0x300 },
        );
        missing_generator.recorder = 1;
        let config = ObservationConfig {
            filters,
            consumers,
            panel_filters: vec![ObservationExpressionFilter {
                label: "Panel Messages \"Messages 1\" advanced filter".into(),
                scope: FilterScope::Message,
                filter: FilterGroup {
                    op: FilterLogic::And,
                    negate: false,
                    children: vec![FilterNode::Rule {
                        field: "nope".into(),
                        op: FilterOp::Equals,
                        value: "x".into(),
                    }],
                },
            }],
            recorder_texts: vec![ObservationRecorderText {
                label: "Recorder \"Record 2\"".into(),
                text: "bad-token".into(),
            }],
            derived,
            triggers: vec![missing_derived, missing_generator],
            sysvars: vec!["ns::existing".into()],
            recorder_ids: vec![1],
            generator_can: vec![],
            generator_fr: vec![],
            ..Default::default()
        };
        let plan = ObservationPlan::compile(&config);
        let text = plan
            .issues
            .iter()
            .map(ObservationIssue::text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!text.contains("duplicate"), "{text}");
        assert!(
            text.contains("parent filter \"missing\" not found"),
            "{text}"
        );
        assert!(text.contains("invalid filter token"), "{text}");
        assert!(
            text.contains("no panels or recorders use this filter"),
            "{text}"
        );
        assert!(
            text.contains("assigned filter \"missing\" not found"),
            "{text}"
        );
        assert!(text.contains("unknown field \"nope\""), "{text}");
        assert!(text.contains("bad-token"), "{text}");
        assert!(text.contains("dependency cycle"), "{text}");
        assert!(text.contains("Computed \"bad\""), "{text}");
        assert!(
            text.contains("derived channel \"missing\" not found"),
            "{text}"
        );
        assert!(
            text.contains("system variable \"ns::missing\" is not defined"),
            "{text}"
        );
        assert!(text.contains("recorder module 9 not found"), "{text}");
        assert!(
            text.contains("generator entry CAN1:0x300 not found"),
            "{text}"
        );
        assert!(plan.errors() >= 8, "{}", plan.errors());
        assert!(plan.warnings() >= 2, "{}", plan.warnings());
        assert_eq!(plan.consumer_count, 3);
        let child = plan
            .filters
            .iter()
            .find(|filter| filter.id == "b")
            .expect("compiled child");
        assert_eq!(child.consumers, 1);
        assert!(child.matches_can(0, 0x100, false), "100 AND CAN1:100");
        assert!(!child.matches_can(1, 0x100, false));
        assert!(!child.matches_can(0, 0x200, false));
    }
}
