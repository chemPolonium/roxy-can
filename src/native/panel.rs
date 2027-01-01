//! Panel operation page: fixed character-grid canvas, widget book, runtime
//! controls and `.rxpanel` import/export.

use std::collections::BTreeMap;

use canvat::{
    BarOrientation, BarStyle, Fill, Key, KeyEvent, Line, MenuItem, MouseButton, MouseEvent,
    MouseKind, Rect, ScrollState, Style, TableState, TextInputOptions, TextInputState, View,
    text_width,
};

use super::app::{Hit, MenuAction, NativeApp, PanelRef, SlotId, Ui};
use super::model;
use super::theme::{Palette, primary_style, secondary_style, st};
use crate::app::App as Session;
use crate::bus::BusCommand;

pub(super) const PAGE_WIDTH: u16 = 80;
pub(super) const PAGE_HEIGHT: u16 = 24;
pub(super) const PAGE_MIN_W: u16 = 20;
pub(super) const PAGE_MIN_H: u16 = 5;
pub(super) const PAGE_MAX_W: u16 = 400;
pub(super) const PAGE_MAX_H: u16 = 300;
const PANEL_FILE_FORMAT: &str = "roxy-can.panel-page";
const PANEL_FILE_VERSION: u64 = 1;

/// Widget size units are character cells: min width/height and default size.
const WIDGET_KINDS: [(&str, &str, u16, u16, u16, u16); 6] = [
    ("button", "Button", 5, 1, 12, 1),
    ("value", "Value", 5, 2, 18, 2),
    ("bar", "Bar", 5, 2, 20, 2),
    ("lamp", "Lamp", 5, 1, 12, 1),
    ("toggle", "Toggle", 5, 1, 14, 1),
    ("setpoint", "Setpoint", 5, 1, 16, 1),
];

pub(super) fn widget_kind_labels() -> Vec<&'static str> {
    WIDGET_KINDS.iter().map(|entry| entry.1).collect()
}

fn kind_spec(kind: &str) -> Option<(&'static str, &'static str, u16, u16, u16, u16)> {
    WIDGET_KINDS
        .iter()
        .find(|entry| entry.0 == kind)
        .map(|entry| (entry.0, entry.1, entry.2, entry.3, entry.4, entry.5))
}

pub(super) fn widget_min_size(kind: &str) -> (u16, u16) {
    kind_spec(kind)
        .map(|(_, _, min_w, min_h, _, _)| (min_w, min_h))
        .unwrap_or((8, 3))
}

pub(super) fn widget_default_size(kind: &str) -> (u16, u16) {
    kind_spec(kind)
        .map(|(_, _, _, _, default_w, default_h)| (default_w, default_h))
        .unwrap_or((16, 5))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShellMode {
    Standard,
    Panel,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PanelPage {
    pub id: String,
    pub name: String,
    pub width: u16,
    pub height: u16,
    pub widgets: Vec<serde_json::Map<String, serde_json::Value>>,
}

impl PanelPage {
    fn default_page() -> Self {
        Self {
            id: "page1".to_string(),
            name: "Overview".to_string(),
            width: PAGE_WIDTH,
            height: PAGE_HEIGHT,
            widgets: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PanelBook {
    pub active_id: String,
    pub pages: Vec<PanelPage>,
}

impl Default for PanelBook {
    fn default() -> Self {
        let page = PanelPage::default_page();
        Self {
            active_id: page.id.clone(),
            pages: vec![page],
        }
    }
}

impl PanelBook {
    pub fn active(&self) -> Option<&PanelPage> {
        self.pages
            .iter()
            .find(|page| page.id == self.active_id)
            .or_else(|| self.pages.first())
    }

    pub fn active_mut(&mut self) -> Option<&mut PanelPage> {
        let id = self.active_id.clone();
        if let Some(index) = self.pages.iter().position(|page| page.id == id) {
            self.pages.get_mut(index)
        } else {
            self.pages.first_mut()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PanelInput {
    Label,
    Digits,
    Min,
    Max,
    Threshold,
    Color,
    Step,
    Script,
    Argument,
    PanelShellAction,
    FrameBus,
    FrameTarget,
    FrameData,
    FrameSignals,
    PosX,
    PosY,
    SizeW,
    SizeH,
    PageName,
    PageWidth,
    PageHeight,
    SetpointValue(String),
}

#[derive(Clone, Debug)]
pub(super) struct PanelDrag {
    pub id: String,
    pub resize: bool,
    pub start_x: u16,
    pub start_y: u16,
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub before: PanelBook,
    pub recorded: bool,
}

pub(super) fn load_panel_book(session: &mut Session, ui: &mut Ui) {
    let mut pages = Vec::new();
    for raw in &session.panel_pages {
        if let Ok(page) = parse_import_page(raw, pages.len()) {
            pages.push(page);
        }
    }
    if pages.is_empty() {
        ui.panel_book = PanelBook::default();
    } else {
        let active = pages[0].id.clone();
        ui.panel_book = PanelBook {
            active_id: active.clone(),
            pages,
        };
        ui.panel_book.active_id = active;
    }
    ui.panel_selected = None;
    ui.panel_edit = false;
    ui.panel_notice.clear();
    ui.panel_undo.clear();
    ui.panel_redo.clear();
    ui.panel_clipboard = None;
    subscribe_panel_sources(session, ui);
}

/// Ensures Panel signal sources selected through the picker (or restored from a
/// project) are subscribed so their snapshot values are available.
fn subscribe_panel_sources(session: &mut Session, ui: &Ui) {
    let mut keys = Vec::new();
    for page in &ui.panel_book.pages {
        for widget in &page.widgets {
            for source in widget_sources(widget) {
                let source = source.trim();
                if source.is_empty()
                    || source.starts_with("sysvar:")
                    || source.starts_with("derived:")
                {
                    continue;
                }
                if let Some(key) = session.resolve_key_text(source)
                    && !keys.contains(&key)
                {
                    keys.push(key);
                }
            }
        }
    }
    for key in keys {
        session.subscribe(key);
    }
}

pub(super) fn save_panel_book(session: &mut Session, ui: &Ui) {
    session.panel_pages = ui.panel_book.pages.iter().map(export_page_value).collect();
}

fn export_page_value(page: &PanelPage) -> serde_json::Value {
    let widgets: Vec<serde_json::Value> = page
        .widgets
        .iter()
        .map(|widget| {
            let mut map = widget.clone();
            map.remove("id");
            serde_json::Value::Object(map)
        })
        .collect();
    serde_json::json!({
        "format": PANEL_FILE_FORMAT,
        "version": PANEL_FILE_VERSION,
        "page": {
            "name": page.name,
            "width": page.width,
            "height": page.height,
            "widgets": widgets,
        }
    })
}

#[cfg(test)]
pub(super) fn widget_id(widget: &serde_json::Map<String, serde_json::Value>) -> String {
    widget_str(widget, "id").to_string()
}

fn widget_str<'a>(widget: &'a serde_json::Map<String, serde_json::Value>, key: &str) -> &'a str {
    widget.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// Ordered signal/SysVar sources for a display widget. Value and Bar widgets
/// store `"sources": [...]`; older/single-source widgets fall back to the
/// legacy `"source"` string.
pub(super) fn widget_sources(widget: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    if let Some(list) = widget.get("sources").and_then(|value| value.as_array()) {
        let sources: Vec<String> = list
            .iter()
            .filter_map(|value| value.as_str())
            .map(str::trim)
            .filter(|source| !source.is_empty())
            .map(str::to_string)
            .collect();
        if !sources.is_empty() || widget.get("sources").is_some() {
            return sources;
        }
    }
    let single = widget_str(widget, "source").trim();
    if single.is_empty() {
        Vec::new()
    } else {
        vec![single.to_string()]
    }
}

fn set_widget_sources(widget: &mut serde_json::Map<String, serde_json::Value>, sources: &[String]) {
    let first = sources.first().cloned().unwrap_or_default();
    set_widget_str(widget, "source", &first);
    widget.insert("sources".into(), serde_json::json!(sources));
}

fn widget_f64(widget: &serde_json::Map<String, serde_json::Value>, key: &str, default: f64) -> f64 {
    widget
        .get(key)
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn widget_u16(widget: &serde_json::Map<String, serde_json::Value>, key: &str, default: u16) -> u16 {
    widget
        .get(key)
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .map(|v| v.round().clamp(0.0, u16::MAX as f64) as u16)
        .unwrap_or(default)
}

fn set_widget_num(widget: &mut serde_json::Map<String, serde_json::Value>, key: &str, value: f64) {
    widget.insert(key.to_string(), serde_json::json!(value));
}

fn set_widget_str(
    widget: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    value: impl Into<String>,
) {
    let value = value.into();
    if value.is_empty() {
        widget.remove(key);
    } else {
        widget.insert(key.to_string(), serde_json::json!(value));
    }
}

fn parse_import_page(raw: &serde_json::Value, index: usize) -> Result<PanelPage, String> {
    let object = raw
        .as_object()
        .ok_or_else(|| "Not a Panel file".to_string())?;
    let page_value = if object.contains_key("format") {
        if object.get("format").and_then(|v| v.as_str()) != Some(PANEL_FILE_FORMAT) {
            return Err("Not a Panel file".into());
        }
        if object.get("version").and_then(|v| v.as_u64()) != Some(PANEL_FILE_VERSION) {
            return Err(format!(
                "Unsupported Panel file version {}",
                object.get("version").and_then(|v| v.as_u64()).unwrap_or(0)
            ));
        }
        object
            .get("page")
            .ok_or_else(|| "No page in this file".to_string())?
    } else if object.contains_key("widgets") {
        // Legacy v1 page document: adopt it as the current file shape.
        raw
    } else {
        return Err("Not a Panel file".into());
    };
    let page = page_value
        .as_object()
        .ok_or_else(|| "No page in this file".to_string())?;
    let width = page
        .get("width")
        .and_then(|v| v.as_f64())
        .filter(|v| v.fract() == 0.0)
        .map(|v| v as i64)
        .ok_or_else(|| "No page in this file".to_string())?;
    let height = page
        .get("height")
        .and_then(|v| v.as_f64())
        .filter(|v| v.fract() == 0.0)
        .map(|v| v as i64)
        .ok_or_else(|| "No page in this file".to_string())?;
    if width < i64::from(PAGE_MIN_W)
        || width > i64::from(PAGE_MAX_W)
        || height < i64::from(PAGE_MIN_H)
        || height > i64::from(PAGE_MAX_H)
    {
        return Err(format!(
            "Canvas must be {PAGE_MIN_W}–{PAGE_MAX_W} wide and {PAGE_MIN_H}–{PAGE_MAX_H} tall in character cells"
        ));
    }
    let width = width as u16;
    let height = height as u16;
    let widgets_raw = page
        .get("widgets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "No controls in this file".to_string())?;
    if widgets_raw.len() > 100 {
        return Err("Too many controls (100 max)".into());
    }
    let mut widgets = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (widget_index, raw_widget) in widgets_raw.iter().enumerate() {
        let where_text = format!("Control {}", widget_index + 1);
        let widget = raw_widget
            .as_object()
            .ok_or_else(|| format!("{where_text}: not an object"))?;
        let kind = widget.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        let Some((kind_code, _, min_w, min_h, _, _)) = kind_spec(kind) else {
            return Err(format!("{where_text}: unknown type \"{}\"", kind));
        };
        let nums = ["x", "y", "w", "h"].map(|key| {
            widget
                .get(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .map(|v| v.round())
        });
        if nums.iter().any(Option::is_none) {
            return Err(format!("{where_text}: position and size must be numbers"));
        }
        let x = nums[0].unwrap() as i64;
        let y = nums[1].unwrap() as i64;
        let w = nums[2].unwrap() as i64;
        let h = nums[3].unwrap() as i64;
        if w < i64::from(min_w) || h < i64::from(min_h) {
            return Err(format!(
                "{where_text}: {} needs at least {min_w} × {min_h} cells",
                kind_spec(kind_code).unwrap().1
            ));
        }
        if x < 0 || y < 0 || x + w > i64::from(width) || y + h > i64::from(height) {
            return Err(format!(
                "{where_text}: outside the {width} × {height} character canvas"
            ));
        }
        if kind_code == "button" {
            let action = widget.get("action").and_then(|v| v.as_str()).unwrap_or("");
            if !matches!(action, "none" | "script" | "send") {
                return Err(format!("{where_text}: unknown action"));
            }
            if action == "send" {
                validate_frame(widget.get("frame"))
                    .map_err(|error| format!("{where_text}: {error}"))?;
            }
        }
        let rect = (x as u16, y as u16, w as u16, h as u16);
        for (ox, oy, ow, oh) in
            widgets
                .iter()
                .map(|existing: &serde_json::Map<String, serde_json::Value>| {
                    (
                        widget_u16(existing, "x", 0),
                        widget_u16(existing, "y", 0),
                        widget_u16(existing, "w", 0),
                        widget_u16(existing, "h", 0),
                    )
                })
        {
            if rect.0 < ox + ow && ox < rect.0 + rect.2 && rect.1 < oy + oh && oy < rect.1 + rect.3
            {
                return Err(format!("{where_text}: overlaps another control"));
            }
        }
        let count = counts.entry(kind_code.to_string()).or_insert(0);
        *count += 1;
        let id = format!("{kind_code}{count}");
        let mut stored = widget.clone();
        stored.insert("id".into(), serde_json::json!(id));
        widgets.push(stored);
    }
    let name = page
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(40).collect::<String>())
        .unwrap_or_else(|| "Imported page".to_string());
    let id = page
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("page{}", index + 1));
    Ok(PanelPage {
        id,
        name,
        width,
        height,
        widgets,
    })
}

fn validate_frame(frame: Option<&serde_json::Value>) -> Result<(), String> {
    let Some(frame) = frame.and_then(|v| v.as_object()) else {
        return Err("Send message needs a valid bus, ID and hex data".into());
    };
    let protocol = frame.get("protocol").and_then(|v| v.as_str()).unwrap_or("");
    if !matches!(protocol, "can" | "fr" | "eth" | "someip") {
        return Err("Send message needs a valid bus, ID and hex data".into());
    }
    let bus = frame
        .get("bus")
        .or_else(|| frame.get("channel"))
        .and_then(|v| v.as_f64())
        .unwrap_or(-1.0);
    if !(0.0..=255.0).contains(&bus) || bus.fract() != 0.0 {
        return Err("Send message needs a valid bus, ID and hex data".into());
    }
    match protocol {
        "can" => {
            let id = frame.get("id").and_then(|v| v.as_f64()).unwrap_or(-1.0);
            let extended = frame
                .get("extended")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let max = if extended {
                0x1fff_ffff as f64
            } else {
                0x7ff as f64
            };
            if id < 0.0 || id > max || id.fract() != 0.0 {
                return Err("Send message needs a valid bus, ID and hex data".into());
            }
        }
        "fr" => {
            let slot = frame.get("slot").and_then(|v| v.as_f64()).unwrap_or(-1.0);
            if !(1.0..=2047.0).contains(&slot) || slot.fract() != 0.0 {
                return Err("Send message needs a valid bus, ID and hex data".into());
            }
        }
        "eth"
            if frame
                .get("frame")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .is_empty() =>
        {
            return Err("Send message needs a valid bus, ID and hex data".into());
        }
        "eth" => {}
        _ => {}
    }
    let encoding = frame
        .get("encoding")
        .and_then(|v| v.as_str())
        .unwrap_or("hex");
    if !matches!(encoding, "hex" | "physical") {
        return Err("encoding must be hex or physical".into());
    }
    if encoding == "physical" {
        if !matches!(protocol, "can" | "fr") {
            return Err("physical encoding is only available for CAN and FlexRay frames".into());
        }
        parse_signal_values(frame.get("signals").and_then(|v| v.as_str()).unwrap_or(""))?;
    }
    Ok(())
}

/// Parses `Name=value; Other=value` signal assignments for a physical Panel
/// send. Invalid tokens are reported instead of silently ignored.
fn parse_signal_values(text: &str) -> Result<BTreeMap<String, f64>, String> {
    let mut out = BTreeMap::new();
    for part in text.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((name, raw)) = part.split_once('=') else {
            return Err(format!("signal entry \"{part}\" must be Name=value"));
        };
        let name = name.trim();
        if name.is_empty() {
            return Err("signal name must not be empty".into());
        }
        let value = raw
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("signal \"{name}\" needs a finite numeric value"))?;
        out.insert(name.to_string(), value);
    }
    Ok(out)
}

fn parse_hex_data(text: &str) -> Result<Vec<u8>, String> {
    let clean: String = text
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != ',')
        .collect();
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    if !clean.len().is_multiple_of(2) || !clean.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("Data must be hex bytes".into());
    }
    let mut out = Vec::new();
    for pair in clean.as_bytes().chunks(2) {
        let byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap_or(""), 16)
            .map_err(|_| "Data must be hex bytes".to_string())?;
        out.push(byte);
    }
    Ok(out)
}

fn format_value(value: Option<f64>, digits: u16) -> String {
    match value {
        Some(value) if value.is_finite() => {
            format!("{:.*}", usize::from(digits.clamp(0, 3)), value)
        }
        _ => "—".to_string(),
    }
}

fn format_display_value(value: Option<f64>, digits: u16, range: Option<(f64, f64)>) -> String {
    crate::dbc::format_fixed_number(value, digits.clamp(0, 3) as u8, range)
}

#[derive(Clone, Debug, Default)]
struct ResolvedSource {
    value: Option<f64>,
    unit: String,
    range: Option<(f64, f64)>,
}

fn parse_sysvar_ref(text: &str) -> Option<(&str, &str)> {
    let trimmed = text.trim();
    let (namespace, name) = trimmed.split_once("::")?;
    if namespace.is_empty() || name.is_empty() {
        return None;
    }
    Some((namespace, name))
}

fn resolve_source(app: &Session, source: &str) -> ResolvedSource {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return ResolvedSource::default();
    }
    if let Some(rest) = trimmed.strip_prefix("sysvar:") {
        let Some((namespace, name)) = parse_sysvar_ref(rest) else {
            return ResolvedSource::default();
        };
        return app
            .snap
            .sysvars
            .iter()
            .find(|view| view.def.namespace == namespace && view.def.name == name)
            .map(|view| ResolvedSource {
                value: Some(view.value),
                unit: view.def.unit.clone(),
                range: view
                    .def
                    .min
                    .zip(view.def.max)
                    .filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && hi > lo),
            })
            .unwrap_or_default();
    }
    if let Some(name) = trimmed.strip_prefix("derived:") {
        let Some(def) = app
            .derived_defs
            .iter()
            .find(|def| def.id == name || def.name == name)
        else {
            return ResolvedSource::default();
        };
        let key = crate::observe::SigKey::derived(&def.id, &def.name);
        let sub = app.snap.subs.iter().find(|sub| sub.key == key);
        return ResolvedSource {
            value: sub.map(|sub| sub.latest),
            unit: sub
                .map(|sub| sub.unit.clone())
                .unwrap_or_else(|| def.unit.clone()),
            range: None,
        };
    }
    let key = app
        .resolve_key_text(trimmed)
        .or_else(|| crate::observe::SigKey::from_text(trimmed));
    let Some(key) = key else {
        return ResolvedSource::default();
    };
    let sub = app.snap.subs.iter().find(|sub| sub.key == key);
    ResolvedSource {
        value: sub.map(|sub| sub.latest),
        unit: sub.map(|sub| sub.unit.clone()).unwrap_or_default(),
        range: app.declared_range(&key),
    }
}

/// Widget geometry is stored in character cells and rendered 1:1 relative to
/// the page canvas top-left corner.
fn widget_rect(widget: &serde_json::Map<String, serde_json::Value>, canvas: Rect) -> Rect {
    let x = widget_u16(widget, "x", 0);
    let y = widget_u16(widget, "y", 0);
    let w = widget_u16(widget, "w", 1).max(1);
    let h = widget_u16(widget, "h", 1).max(1);
    Rect::new(canvas.x.saturating_add(x), canvas.y.saturating_add(y), w, h)
}

impl NativeApp {
    pub(super) fn set_shell_mode(&mut self, mode: ShellMode) {
        if self.ui.shell_mode == mode {
            return;
        }
        self.ui.shell_mode = mode;
        self.ui.panel_edit = false;
        self.ui.panel_selected = None;
        self.ui.panel_input = None;
        self.ui.panel_input_slot = None;
        self.ui.panel_input_page = None;
        self.ui.panel_drag = None;
        self.ui.panel_add_select.close();
        self.ui.panel_add_select.set_selected(None);
        self.ui.panel_add_popup = None;
        self.ui.maximized_slot = None;
    }

    pub(super) fn handle_panel_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        if self.ui.panel_edit && self.ui.panel_add_select.is_open() {
            let before = self.ui.panel_add_select.selected();
            let _ = self.ui.panel_add_select.handle_key(ev.key);
            let after = self.ui.panel_add_select.selected();
            let closed = !self.ui.panel_add_select.is_open();
            if closed {
                self.ui.panel_add_select.set_selected(None);
                if after != before
                    && let Some(index) = after
                    && let Some(spec) = WIDGET_KINDS.get(index)
                {
                    self.execute_panel_action(PanelShellAction::AddWidgetKind(spec.0.to_string()));
                }
            }
            return;
        }
        if self.ui.panel_input.is_some() {
            match ev.key {
                Key::Esc => {
                    self.ui.panel_input = None;
                    self.ui.panel_notice.clear();
                    return;
                }
                Key::Enter => {
                    let _ = self.commit_panel_input();
                    return;
                }
                _ => {}
            }
            if let Some((_, input)) = self.ui.panel_input.as_mut() {
                input.handle_key(ev, ticks);
            }
            return;
        }
        if self.ui.panel_edit && ev.ctrl && !ev.alt {
            let handled = match ev.key {
                Key::Char('z') | Key::Char('Z') if ev.shift => {
                    self.execute_panel_action(PanelShellAction::Redo);
                    true
                }
                Key::Char('z') | Key::Char('Z') => {
                    self.execute_panel_action(PanelShellAction::Undo);
                    true
                }
                Key::Char('y') | Key::Char('Y') => {
                    self.execute_panel_action(PanelShellAction::Redo);
                    true
                }
                Key::Char('c') | Key::Char('C') => {
                    self.execute_panel_action(PanelShellAction::CopyWidget);
                    true
                }
                Key::Char('v') | Key::Char('V') => {
                    self.execute_panel_action(PanelShellAction::PasteWidget);
                    true
                }
                _ => false,
            };
            if handled {
                return;
            }
        }
        match ev.key {
            Key::Esc => {
                if self.ui.panel_edit {
                    self.ui.panel_edit = false;
                    self.ui.panel_selected = None;
                    self.ui.panel_notice.clear();
                } else if self.ui.shell_mode == ShellMode::Panel {
                    self.ui.shell_mode = ShellMode::Standard;
                } else {
                    self.ui.focused_table = None;
                    self.ui.close_menu();
                }
            }
            Key::Up => self.panel_scroll(-1),
            Key::Down => self.panel_scroll(1),
            Key::Tab if self.ui.panel_edit => {
                let count = self
                    .ui
                    .panel_book
                    .active()
                    .map(|page| page.widgets.len())
                    .unwrap_or(0);
                if count > 0 {
                    let current = self.ui.panel_selected.as_ref().and_then(|id| {
                        self.ui.panel_book.active().and_then(|page| {
                            page.widgets
                                .iter()
                                .position(|widget| widget_str(widget, "id") == id.as_str())
                        })
                    });
                    let next = match current {
                        Some(index) => (index + 1) % count,
                        None => 0,
                    };
                    self.ui.panel_selected = self.ui.panel_book.active().and_then(|page| {
                        page.widgets
                            .get(next)
                            .map(|widget| widget_str(widget, "id").to_string())
                    });
                }
            }
            _ => {}
        }
    }

    fn panel_scroll(&mut self, delta: i64) {
        self.ui.panel_scroll.scroll_by(delta as i32);
    }

    fn start_panel_input(&mut self, key: PanelInput) {
        let same = self
            .ui
            .panel_input
            .as_ref()
            .is_some_and(|(active, _)| *active == key);
        if same {
            return;
        }
        if !self.commit_panel_input() {
            return;
        }
        let value = self.panel_input_value(&key);
        self.ui.panel_input = Some((key, TextInputState::with_text(value)));
        self.ui.panel_input_slot = None;
        self.ui.panel_input_page = None;
        self.ui.panel_notice.clear();
    }

    fn panel_selected_widget(&self) -> Option<serde_json::Map<String, serde_json::Value>> {
        let page = self.ui.panel_book.active()?;
        let id = self.ui.panel_selected.as_ref()?;
        page.widgets
            .iter()
            .find(|widget| widget_str(widget, "id") == id.as_str())
            .cloned()
    }

    fn panel_input_value(&self, key: &PanelInput) -> String {
        let current = self.panel_selected_widget().unwrap_or_default();
        if let Some(modal) = &self.ui.modal {
            let _ = modal;
        }
        let page = self.ui.panel_book.active().cloned();
        match key {
            PanelInput::PageName => page.map(|page| page.name).unwrap_or_default(),
            PanelInput::PageWidth => page.map(|page| page.width.to_string()).unwrap_or_default(),
            PanelInput::PageHeight => page.map(|page| page.height.to_string()).unwrap_or_default(),
            PanelInput::SetpointValue(_) => widget_str(&current, "value").to_string(),
            PanelInput::Label => widget_str(&current, "label").to_string(),
            PanelInput::Digits => super::app::fmt_num(widget_f64(&current, "digits", 1.0)),
            PanelInput::Min => super::app::fmt_num(widget_f64(&current, "min", 0.0)),
            PanelInput::Max => super::app::fmt_num(widget_f64(&current, "max", 100.0)),
            PanelInput::Threshold => super::app::fmt_num(widget_f64(&current, "threshold", 0.0)),
            PanelInput::Color => widget_u16(&current, "color", 1).to_string(),
            PanelInput::Step => super::app::fmt_num(widget_f64(&current, "step", 1.0)),
            PanelInput::Script => widget_str(&current, "script").to_string(),
            PanelInput::Argument => super::app::fmt_num(widget_f64(&current, "argument", 0.0)),
            PanelInput::PanelShellAction => widget_str(&current, "panelAction").to_string(),
            PanelInput::FrameBus => frame_value(&current, "bus", "0"),
            PanelInput::FrameTarget => frame_target_text(&current),
            PanelInput::FrameData => frame_value(&current, "data", ""),
            PanelInput::FrameSignals => frame_value(&current, "signals", ""),
            PanelInput::PosX => widget_u16(&current, "x", 0).to_string(),
            PanelInput::PosY => widget_u16(&current, "y", 0).to_string(),
            PanelInput::SizeW => widget_u16(&current, "w", 1).to_string(),
            PanelInput::SizeH => widget_u16(&current, "h", 1).to_string(),
        }
    }

    pub(super) fn commit_panel_input(&mut self) -> bool {
        let Some((key, input)) = self.ui.panel_input.as_ref() else {
            return true;
        };
        let key = key.clone();
        let text = input.text().to_string();
        if matches!(key, PanelInput::SetpointValue(_)) {
            return self.commit_panel_setpoint();
        }
        if matches!(key, PanelInput::PageName) {
            let name = text.trim().chars().take(40).collect::<String>();
            if name.is_empty() {
                self.ui.panel_notice = "page name must not be empty".into();
                return false;
            }
            let before = self.panel_snapshot();
            if let Some(page) = self.ui.panel_book.active_mut() {
                page.name = name;
            }
            self.ui.panel_input = None;
            self.ui.panel_notice.clear();
            save_panel_book(&mut self.session, &self.ui);
            self.record_panel_change(before);
            return true;
        }
        if matches!(key, PanelInput::PageWidth | PanelInput::PageHeight) {
            let Some(page) = self.ui.panel_book.active().cloned() else {
                return true;
            };
            let width_field = matches!(key, PanelInput::PageWidth);
            let (label, min, max) = if width_field {
                ("width", PAGE_MIN_W, PAGE_MAX_W)
            } else {
                ("height", PAGE_MIN_H, PAGE_MAX_H)
            };
            let Some(value) = text
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|v| (min..=max).contains(v))
            else {
                self.ui.panel_notice = format!("{label} must be {min}–{max} character cells");
                return false;
            };
            let new_width = if width_field { value } else { page.width };
            let new_height = if width_field { page.height } else { value };
            if page.widgets.iter().any(|widget| {
                let x = widget_u16(widget, "x", 0);
                let y = widget_u16(widget, "y", 0);
                let w = widget_u16(widget, "w", 1).max(1);
                let h = widget_u16(widget, "h", 1).max(1);
                x.saturating_add(w) > new_width || y.saturating_add(h) > new_height
            }) {
                self.ui.panel_notice =
                    "controls would fall outside the new canvas; move or delete them first".into();
                return false;
            }
            let before = self.panel_snapshot();
            if let Some(page) = self.ui.panel_book.active_mut() {
                page.width = new_width;
                page.height = new_height;
            }
            self.ui.panel_input = None;
            self.ui.panel_notice.clear();
            save_panel_book(&mut self.session, &self.ui);
            self.record_panel_change(before);
            return true;
        }
        let page_dims = self
            .ui
            .panel_book
            .active()
            .map(|page| (page.width, page.height));
        let Some((page_w, page_h)) = page_dims else {
            return true;
        };
        let Some(id) = self.ui.panel_selected.clone() else {
            return true;
        };
        let before = self.panel_snapshot();
        let Some(page) = self.ui.panel_book.active_mut() else {
            return true;
        };
        let Some(widget) = page
            .widgets
            .iter_mut()
            .find(|widget| widget_str(widget, "id") == id.as_str())
        else {
            return true;
        };
        let kind = widget_str(widget, "kind").to_string();
        let min = widget_min_size(&kind);
        let result: Result<(), String> = match key {
            PanelInput::Label => {
                set_widget_str(widget, "label", text.trim());
                Ok(())
            }
            PanelInput::Digits => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| {
                    set_widget_num(widget, "digits", v.round().clamp(0.0, 3.0));
                })
                .ok_or_else(|| "digits must be a number 0..3".to_string()),
            PanelInput::Min => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| set_widget_num(widget, "min", v))
                .ok_or_else(|| "min must be a number".to_string()),
            PanelInput::Max => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| set_widget_num(widget, "max", v))
                .ok_or_else(|| "max must be a number".to_string()),
            PanelInput::Threshold => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| set_widget_num(widget, "threshold", v))
                .ok_or_else(|| "threshold must be a number".to_string()),
            PanelInput::Color => text
                .trim()
                .parse::<u16>()
                .ok()
                .map(|v| set_widget_num(widget, "color", f64::from(v.min(63))))
                .ok_or_else(|| "colour must be 0..63".to_string()),
            PanelInput::Step => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| set_widget_num(widget, "step", v))
                .ok_or_else(|| "step must be a positive number".to_string()),
            PanelInput::Script => {
                set_widget_str(widget, "script", text.trim());
                Ok(())
            }
            PanelInput::Argument => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| set_widget_num(widget, "argument", v))
                .ok_or_else(|| "argument must be a number".to_string()),
            PanelInput::PanelShellAction => {
                set_widget_str(widget, "panelAction", text.trim());
                Ok(())
            }
            PanelInput::FrameBus => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 255.0)
                .map(|v| set_frame_value(widget, "bus", Some(serde_json::json!(v.round()))))
                .ok_or_else(|| "frame bus must be 0..255".to_string()),
            PanelInput::FrameTarget => {
                let protocol = frame_value(widget, "protocol", "can");
                let target = text.trim();
                match protocol.as_str() {
                    "can" => u32::from_str_radix(
                        target.trim_start_matches("0x").trim_start_matches("0X"),
                        16,
                    )
                    .ok()
                    .map(|id| set_frame_value(widget, "id", Some(serde_json::json!(id))))
                    .ok_or_else(|| "CAN frame ID must be hex".to_string()),
                    "fr" => target
                        .parse::<u16>()
                        .ok()
                        .filter(|slot| (1..=2047).contains(slot))
                        .map(|slot| set_frame_value(widget, "slot", Some(serde_json::json!(slot))))
                        .ok_or_else(|| "FlexRay slot must be 1..2047".to_string()),
                    "eth" => {
                        set_frame_value(widget, "frame", Some(serde_json::json!(target)));
                        Ok(())
                    }
                    _ => u16::from_str_radix(
                        target.trim_start_matches("0x").trim_start_matches("0X"),
                        16,
                    )
                    .map(|service| {
                        set_frame_value(widget, "service", Some(serde_json::json!(service)));
                    })
                    .map_err(|_| "SOME/IP service must be hex".to_string()),
                }
            }
            PanelInput::FrameData => match parse_hex_data(&text) {
                Ok(_) => {
                    set_frame_value(widget, "data", Some(serde_json::json!(text.trim())));
                    Ok(())
                }
                Err(error) => Err(error),
            },
            PanelInput::FrameSignals => match parse_signal_values(&text) {
                Ok(_) => {
                    let trimmed = text.trim();
                    set_frame_value(
                        widget,
                        "signals",
                        (!trimmed.is_empty()).then(|| serde_json::json!(trimmed)),
                    );
                    Ok(())
                }
                Err(error) => Err(error),
            },
            PanelInput::PosX => {
                parse_geom(&text, 0, page_w.saturating_sub(widget_u16(widget, "w", 1)))
                    .map(|value| set_widget_num(widget, "x", f64::from(value)))
            }
            PanelInput::PosY => {
                parse_geom(&text, 0, page_h.saturating_sub(widget_u16(widget, "h", 1)))
                    .map(|value| set_widget_num(widget, "y", f64::from(value)))
            }
            PanelInput::SizeW => parse_geom(&text, min.0, page_w).and_then(|value| {
                let x = widget_u16(widget, "x", 0);
                if x + value > page_w {
                    Err("control must stay inside the canvas".into())
                } else {
                    set_widget_num(widget, "w", f64::from(value));
                    Ok(())
                }
            }),
            PanelInput::SizeH => parse_geom(&text, min.1, page_h).and_then(|value| {
                let y = widget_u16(widget, "y", 0);
                if y + value > page_h {
                    Err("control must stay inside the canvas".into())
                } else {
                    set_widget_num(widget, "h", f64::from(value));
                    Ok(())
                }
            }),
            PanelInput::PageName
            | PanelInput::PageWidth
            | PanelInput::PageHeight
            | PanelInput::SetpointValue(_) => Ok(()),
        };
        match result {
            Ok(()) => {
                self.ui.panel_input = None;
                self.ui.panel_notice.clear();
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
                true
            }
            Err(error) => {
                self.ui.panel_notice = error;
                false
            }
        }
    }

    fn handle_panel_add_mouse(&mut self, m: MouseEvent) {
        let Some(layout) = self.ui.panel_add_popup else {
            return;
        };
        if matches!(m.kind, MouseKind::Move) {
            if layout.rect.contains(m.x, m.y) {
                let _ = self.ui.panel_add_select.handle_mouse_popup(&layout, m);
            }
            return;
        }
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown)
            && layout.rect.contains(m.x, m.y)
        {
            let key = if m.kind == MouseKind::ScrollUp {
                Key::Up
            } else {
                Key::Down
            };
            let _ = self.ui.panel_add_select.handle_key(key);
            return;
        }
        if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
            if layout.rect.contains(m.x, m.y) {
                let before = self.ui.panel_add_select.selected();
                let _ = self.ui.panel_add_select.handle_mouse_popup(&layout, m);
                let after = self.ui.panel_add_select.selected();
                let chosen = (after != before)
                    .then_some(after)
                    .flatten()
                    .and_then(|index| WIDGET_KINDS.get(index).map(|spec| spec.0.to_string()));
                if !self.ui.panel_add_select.is_open() {
                    self.ui.panel_add_select.set_selected(None);
                }
                if let Some(kind) = chosen {
                    self.execute_panel_action(PanelShellAction::AddWidgetKind(kind));
                }
            } else {
                self.ui.panel_add_select.close();
                self.ui.panel_add_select.set_selected(None);
            }
        }
    }

    fn open_panel_page_menu(&mut self, m: MouseEvent) {
        let multi = self.ui.panel_book.pages.len() > 1;
        let delete_item = if multi {
            MenuItem::action("Delete").danger()
        } else {
            MenuItem::action("Delete").danger().disabled()
        };
        let items = vec![
            MenuItem::action("Duplicate"),
            MenuItem::action("Rename"),
            delete_item,
        ];
        let actions = vec![
            Some(MenuAction::PanelShellCmd(PanelShellAction::PageDuplicate)),
            Some(MenuAction::PanelShellCmd(PanelShellAction::RenamePage)),
            multi.then_some(MenuAction::PanelShellCmd(PanelShellAction::PageDelete)),
        ];
        self.open_context_menu_at_size(
            self.ui.view_width,
            self.ui.view_height,
            Rect::new(m.x, m.y, 1, 1),
            items,
            actions,
        );
    }

    fn open_panel_widget_menu(&mut self, m: MouseEvent) {
        let can_paste = self.ui.panel_clipboard.is_some();
        let paste_item = if can_paste {
            MenuItem::action("Paste")
        } else {
            MenuItem::action("Paste").disabled()
        };
        let items = vec![
            MenuItem::action("Copy"),
            paste_item,
            MenuItem::separator(),
            MenuItem::action("Duplicate"),
            MenuItem::action("Delete").danger(),
        ];
        let actions = vec![
            Some(MenuAction::PanelShellCmd(PanelShellAction::CopyWidget)),
            can_paste.then_some(MenuAction::PanelShellCmd(PanelShellAction::PasteWidget)),
            None,
            Some(MenuAction::PanelShellCmd(PanelShellAction::DuplicateWidget)),
            Some(MenuAction::PanelShellCmd(PanelShellAction::DeleteWidget)),
        ];
        self.open_context_menu_at_size(
            self.ui.view_width,
            self.ui.view_height,
            Rect::new(m.x, m.y, 1, 1),
            items,
            actions,
        );
    }

    pub(super) fn handle_panel_mouse(&mut self, m: MouseEvent) {
        if self.ui.panel_edit && self.ui.panel_add_select.is_open() {
            self.handle_panel_add_mouse(m);
            return;
        }
        if matches!(m.kind, MouseKind::Down(MouseButton::Right)) {
            let tab_id = self
                .ui
                .panel_tabs
                .iter()
                .find(|(rect, _)| rect.contains(m.x, m.y))
                .map(|(_, id)| id.clone());
            if let Some(id) = tab_id {
                self.ui.panel_book.active_id = id;
                self.ui.panel_selected = None;
                self.ui.panel_input = None;
                self.ui.panel_scroll = ScrollState::new();
                self.ui.panel_notice.clear();
                self.open_panel_page_menu(m);
                return;
            }
            if self.ui.panel_edit
                && let Some(canvas) = self.ui.panel_canvas
                && canvas.contains(m.x, m.y)
            {
                let target = self.ui.panel_book.active().and_then(|page| {
                    page.widgets.iter().rev().find_map(|widget| {
                        widget_rect(widget, canvas)
                            .contains(m.x, m.y)
                            .then(|| widget_str(widget, "id").to_string())
                    })
                });
                if let Some(id) = target {
                    self.ui.panel_selected = Some(id);
                    self.ui.panel_input = None;
                    self.ui.panel_notice.clear();
                    self.open_panel_widget_menu(m);
                    return;
                }
            }
        }
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown)
            && let Some(rect) = self.ui.panel_inspector
            && rect.contains(m.x, m.y)
        {
            self.ui.panel_scroll.handle_mouse(rect, m);
            return;
        }
        let Some(canvas) = self.ui.panel_canvas else {
            return;
        };
        if let Some(drag) = self.ui.panel_drag.clone() {
            match m.kind {
                MouseKind::Drag(MouseButton::Left) | MouseKind::Up(MouseButton::Left) => {
                    let Some(page) = self.ui.panel_book.active().cloned() else {
                        self.ui.panel_drag = None;
                        return;
                    };
                    let dx = i32::from(m.x) - i32::from(drag.start_x);
                    let dy = i32::from(m.y) - i32::from(drag.start_y);
                    let kind = self
                        .panel_selected_widget()
                        .map(|widget| widget_str(&widget, "kind").to_string())
                        .unwrap_or_default();
                    let min = widget_min_size(&kind);
                    let (mut x, mut y, mut w, mut h) = (
                        i32::from(drag.x),
                        i32::from(drag.y),
                        i32::from(drag.w),
                        i32::from(drag.h),
                    );
                    if drag.resize {
                        let max_w = i32::from(page.width) - x;
                        let max_h = i32::from(page.height) - y;
                        w = (w + dx).clamp(i32::from(min.0), max_w.max(i32::from(min.0)));
                        h = (h + dy).clamp(i32::from(min.1), max_h.max(i32::from(min.1)));
                    } else {
                        x = (x + dx).clamp(0, i32::from(page.width) - w);
                        y = (y + dy).clamp(0, i32::from(page.height) - h);
                    }
                    let changed = x != i32::from(drag.x)
                        || y != i32::from(drag.y)
                        || w != i32::from(drag.w)
                        || h != i32::from(drag.h);
                    if changed
                        && let Some(drag) = self.ui.panel_drag.as_mut()
                        && !drag.recorded
                    {
                        let before = (drag.before.clone(), self.ui.panel_selected.clone());
                        self.ui.panel_undo.push(before);
                        if self.ui.panel_undo.len() > 64 {
                            self.ui.panel_undo.remove(0);
                        }
                        self.ui.panel_redo.clear();
                        if let Some(drag) = self.ui.panel_drag.as_mut() {
                            drag.recorded = true;
                        }
                    }
                    if let Some(page) = self.ui.panel_book.active_mut()
                        && let Some(widget) = page
                            .widgets
                            .iter_mut()
                            .find(|widget| widget_str(widget, "id") == drag.id.as_str())
                    {
                        set_widget_num(widget, "x", f64::from(x));
                        set_widget_num(widget, "y", f64::from(y));
                        set_widget_num(widget, "w", f64::from(w));
                        set_widget_num(widget, "h", f64::from(h));
                    }
                    if matches!(m.kind, MouseKind::Up(MouseButton::Left)) {
                        self.ui.panel_drag = None;
                        save_panel_book(&mut self.session, &self.ui);
                    }
                    return;
                }
                _ => {}
            }
        }
        if let MouseKind::Down(MouseButton::Left) = m.kind {
            if self.ui.panel_edit && canvas.contains(m.x, m.y) {
                let target = self.ui.panel_book.active().and_then(|page| {
                    page.widgets.iter().rev().find_map(|widget| {
                        let rect = widget_rect(widget, canvas);
                        if !rect.contains(m.x, m.y) {
                            return None;
                        }
                        let resize = m.x == rect.right().saturating_sub(1)
                            && m.y == rect.bottom().saturating_sub(1);
                        Some((
                            widget_str(widget, "id").to_string(),
                            widget_u16(widget, "x", 0),
                            widget_u16(widget, "y", 0),
                            widget_u16(widget, "w", 1),
                            widget_u16(widget, "h", 1),
                            resize,
                        ))
                    })
                });
                if let Some((id, x, y, w, h, resize)) = target {
                    self.ui.panel_selected = Some(id.clone());
                    let before = self.ui.panel_book.clone();
                    self.ui.panel_drag = Some(PanelDrag {
                        id,
                        resize,
                        start_x: m.x,
                        start_y: m.y,
                        x,
                        y,
                        w,
                        h,
                        before,
                        recorded: false,
                    });
                    self.ui.panel_input = None;
                    self.ui.panel_notice.clear();
                    return;
                }
                if self.ui.modal.is_none() && self.ui.menu.is_none() {
                    self.ui.panel_selected = None;
                    self.ui.panel_input = None;
                    self.ui.panel_notice.clear();
                    return;
                }
            }
            let hits = self.take_modal_hit(m);
            match hits {
                Some(Hit::Panel(action)) => self.execute_panel_action(action),
                _ => {
                    if !self.ui.panel_edit && canvas.contains(m.x, m.y) {
                        let widget_id = self.ui.panel_book.active().and_then(|page| {
                            page.widgets.iter().find_map(|widget| {
                                let rect = widget_rect(widget, canvas);
                                rect.contains(m.x, m.y)
                                    .then(|| widget_str(widget, "id").to_string())
                            })
                        });
                        if let Some(id) = widget_id {
                            self.press_panel_widget(&id);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn execute_panel_action(&mut self, action: PanelShellAction) {
        if let PanelShellAction::StartInput(key) = &action {
            self.start_panel_input(key.clone());
            self.position_started_text_input();
            return;
        }
        if !self.commit_panel_input() {
            return;
        }
        self.ui.panel_notice.clear();
        match action {
            PanelShellAction::EditToggle => {
                self.ui.panel_edit = !self.ui.panel_edit;
                self.ui.panel_selected = None;
                self.ui.panel_input = None;
                self.ui.panel_drag = None;
                self.ui.panel_add_select.close();
                self.ui.panel_add_select.set_selected(None);
                self.ui.panel_add_popup = None;
            }
            PanelShellAction::SelectPage(id) => {
                if self.ui.panel_book.pages.iter().any(|page| page.id == id) {
                    self.ui.panel_book.active_id = id;
                    self.ui.panel_selected = None;
                    self.ui.panel_input = None;
                    self.ui.panel_scroll = ScrollState::new();
                    self.ui.panel_notice.clear();
                }
            }
            PanelShellAction::RenamePage => {
                self.start_panel_input(PanelInput::PageName);
            }
            PanelShellAction::PageNew => {
                let mut n = self.ui.panel_book.pages.len() + 1;
                while self
                    .ui
                    .panel_book
                    .pages
                    .iter()
                    .any(|page| page.id == format!("page{n}"))
                {
                    n += 1;
                }
                let (width, height) = self
                    .ui
                    .panel_book
                    .active()
                    .map(|page| (page.width, page.height))
                    .unwrap_or((PAGE_WIDTH, PAGE_HEIGHT));
                let mut name = format!("Page {n}");
                let mut suffix = 2;
                while self
                    .ui
                    .panel_book
                    .pages
                    .iter()
                    .any(|page| page.name == name)
                {
                    name = format!("Page {n} {suffix}");
                    suffix += 1;
                }
                let page = PanelPage {
                    id: format!("page{n}"),
                    name,
                    width,
                    height,
                    widgets: Vec::new(),
                };
                let before = self.panel_snapshot();
                self.ui.panel_book.active_id = page.id.clone();
                self.ui.panel_book.pages.push(page);
                self.ui.panel_selected = None;
                self.ui.panel_edit = true;
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::PageDuplicate => {
                let Some(source) = self.ui.panel_book.active().cloned() else {
                    return;
                };
                let mut n = self.ui.panel_book.pages.len() + 1;
                while self
                    .ui
                    .panel_book
                    .pages
                    .iter()
                    .any(|page| page.id == format!("page{n}"))
                {
                    n += 1;
                }
                let copy_id = format!("page{n}");
                let name = format!("{} copy", source.name);
                let page = PanelPage {
                    id: copy_id.clone(),
                    name,
                    width: source.width,
                    height: source.height,
                    widgets: source.widgets.clone(),
                };
                let before = self.panel_snapshot();
                self.ui.panel_book.active_id = copy_id;
                self.ui.panel_book.pages.push(page);
                self.ui.panel_selected = None;
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::PageDelete => {
                if self.ui.panel_book.pages.len() <= 1 {
                    self.ui.panel_notice = "keep at least one page".into();
                    return;
                }
                let before = self.panel_snapshot();
                let active = self.ui.panel_book.active_id.clone();
                let Some(deleted) = self
                    .ui
                    .panel_book
                    .pages
                    .iter()
                    .position(|page| page.id == active)
                else {
                    return;
                };
                self.ui.panel_book.pages.retain(|page| page.id != active);
                self.ui.panel_book.active_id = self.ui.panel_book.pages[0].id.clone();
                self.ui.panel_selected = None;
                // Slot Panel views store the page index. Close views of the
                // deleted page and shift the ones after it down.
                for column in &mut self.ui.dock.columns {
                    for slot in &mut column.slots {
                        let Some(PanelRef { kind, id }) = &mut slot.panel else {
                            continue;
                        };
                        if *kind != super::app::PanelKind::PanelPage {
                            continue;
                        }
                        let index = *id as usize;
                        if index == deleted {
                            slot.panel = None;
                        } else if index > deleted {
                            *id = id.saturating_sub(1);
                        }
                    }
                }
                if self.ui.panel_input_page == Some(deleted) {
                    self.ui.panel_input = None;
                    self.ui.panel_input_slot = None;
                    self.ui.panel_input_page = None;
                } else if let Some(page) = self.ui.panel_input_page.as_mut()
                    && *page > deleted
                {
                    *page -= 1;
                }
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::OpenAddMenu => {
                self.ui.panel_add_select.set_selected(None);
                if self.ui.panel_add_select.is_open() {
                    self.ui.panel_add_select.close();
                } else {
                    self.ui.panel_add_select.open();
                }
            }
            PanelShellAction::AddWidgetKind(kind) => {
                self.ui.panel_add_select.close();
                self.ui.panel_add_select.set_selected(None);
                let Some(kind) = WIDGET_KINDS
                    .iter()
                    .find(|entry| entry.0 == kind)
                    .map(|entry| entry.0)
                else {
                    self.ui.panel_notice = "unknown widget type".into();
                    return;
                };
                let before = self.panel_snapshot();
                let Some(page) = self.ui.panel_book.active_mut() else {
                    return;
                };
                let (min_w, min_h) = widget_min_size(kind);
                let (default_w, default_h) = widget_default_size(kind);
                let w = default_w.min(page.width).max(min_w);
                let h = default_h.min(page.height).max(min_h);
                let mut position = None;
                let mut y = 0u16;
                while y + h <= page.height && position.is_none() {
                    let mut x = 0u16;
                    while x + w <= page.width {
                        let overlaps = page.widgets.iter().any(|widget| {
                            let wx = widget_u16(widget, "x", 0);
                            let wy = widget_u16(widget, "y", 0);
                            let ww = widget_u16(widget, "w", 0);
                            let wh = widget_u16(widget, "h", 0);
                            x < wx + ww && wx < x + w && y < wy + wh && wy < y + h
                        });
                        if !overlaps {
                            position = Some((x, y));
                            break;
                        }
                        x += 2;
                    }
                    y += 2;
                }
                let Some((x, y)) = position else {
                    self.ui.panel_notice = "no free grid space for another control".into();
                    return;
                };
                let mut count = page
                    .widgets
                    .iter()
                    .filter(|widget| widget_str(widget, "kind") == kind)
                    .count()
                    + 1;
                while page
                    .widgets
                    .iter()
                    .any(|widget| widget_str(widget, "id") == format!("{kind}{count}"))
                {
                    count += 1;
                }
                let id = format!("{kind}{count}");
                let mut widget = serde_json::Map::new();
                widget.insert("id".into(), serde_json::json!(id));
                widget.insert("kind".into(), serde_json::json!(kind));
                let label = kind_spec(kind).map(|spec| spec.1).unwrap_or("Control");
                widget.insert("label".into(), serde_json::json!(label));
                widget.insert("x".into(), serde_json::json!(x));
                widget.insert("y".into(), serde_json::json!(y));
                widget.insert("w".into(), serde_json::json!(w));
                widget.insert("h".into(), serde_json::json!(h));
                match kind {
                    "button" => {
                        widget.insert("action".into(), serde_json::json!("none"));
                        widget.insert("argument".into(), serde_json::json!(0));
                    }
                    "value" => {
                        widget.insert("source".into(), serde_json::json!(""));
                        widget.insert("sources".into(), serde_json::json!([]));
                        widget.insert("digits".into(), serde_json::json!(1));
                    }
                    "lamp" => {
                        widget.insert("source".into(), serde_json::json!(""));
                        widget.insert("threshold".into(), serde_json::json!(0.5));
                        widget.insert("color".into(), serde_json::json!(1));
                    }
                    "bar" => {
                        widget.insert("source".into(), serde_json::json!(""));
                        widget.insert("sources".into(), serde_json::json!([]));
                        widget.insert("min".into(), serde_json::json!(0));
                        widget.insert("max".into(), serde_json::json!(100));
                        widget.insert("digits".into(), serde_json::json!(1));
                    }
                    "toggle" => {
                        widget.insert("sysvar".into(), serde_json::json!(""));
                    }
                    "setpoint" => {
                        widget.insert("target".into(), serde_json::json!("sysvar"));
                        widget.insert("sysvar".into(), serde_json::json!(""));
                        widget.insert("source".into(), serde_json::json!(""));
                        widget.insert("digits".into(), serde_json::json!(1));
                        widget.insert("step".into(), serde_json::json!(1));
                        widget.insert("panelAction".into(), serde_json::json!(""));
                    }
                    _ => {}
                }
                let new_id = id.clone();
                page.widgets.push(widget);
                self.ui.panel_selected = Some(new_id);
                let _ = (min_w, min_h);
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::SelectWidget(id) => {
                self.ui.panel_selected = Some(id);
                self.ui.panel_scroll = ScrollState::new();
            }
            PanelShellAction::DeleteWidget => {
                let Some(id) = self.ui.panel_selected.clone() else {
                    return;
                };
                let before = self.panel_snapshot();
                if let Some(page) = self.ui.panel_book.active_mut() {
                    page.widgets
                        .retain(|widget| widget_str(widget, "id") != id.as_str());
                }
                self.ui.panel_selected = None;
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::DuplicateWidget => {
                let Some(widget) = self.panel_selected_widget() else {
                    return;
                };
                let before = self.panel_snapshot();
                let Some(page) = self.ui.panel_book.active_mut() else {
                    return;
                };
                let kind = widget_str(&widget, "kind").to_string();
                let mut count = page
                    .widgets
                    .iter()
                    .filter(|existing| widget_str(existing, "kind") == kind)
                    .count()
                    + 1;
                while page
                    .widgets
                    .iter()
                    .any(|existing| widget_str(existing, "id") == format!("{kind}{count}"))
                {
                    count += 1;
                }
                let mut copy = widget.clone();
                copy.insert("id".into(), serde_json::json!(format!("{kind}{count}")));
                let dx = 2u16;
                let dy = 2u16;
                let w = widget_u16(&copy, "w", 1);
                let h = widget_u16(&copy, "h", 1);
                let x = (widget_u16(&copy, "x", 0) + dx).min(page.width.saturating_sub(w));
                let y = (widget_u16(&copy, "y", 0) + dy).min(page.height.saturating_sub(h));
                set_widget_num(&mut copy, "x", f64::from(x));
                set_widget_num(&mut copy, "y", f64::from(y));
                let id = widget_str(&copy, "id").to_string();
                page.widgets.push(copy);
                self.ui.panel_selected = Some(id);
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::ButtonActionMenu => {
                let current = match self.selected_widget_mut() {
                    Some(widget) => widget_str(widget, "action").to_string(),
                    None => return,
                };
                self.open_dropdown(
                    [
                        ("none", "None"),
                        ("script", "Script action"),
                        ("send", "Send message"),
                    ]
                    .into_iter()
                    .map(|(value, label)| {
                        (
                            label.to_string(),
                            value == current,
                            MenuAction::PanelShellCmd(PanelShellAction::SetButtonAction(
                                value.to_string(),
                            )),
                        )
                    })
                    .collect(),
                );
            }
            PanelShellAction::SetButtonAction(action) => {
                let before = self.panel_snapshot();
                if let Some(widget) = self.selected_widget_mut() {
                    widget.insert("action".into(), serde_json::json!(action));
                }
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::SetpointTargetMenu => {
                let current = match self.selected_widget_mut() {
                    Some(widget) => {
                        if widget_str(widget, "target") == "signal" {
                            "signal".to_string()
                        } else {
                            "sysvar".to_string()
                        }
                    }
                    None => return,
                };
                self.open_dropdown(
                    [("sysvar", "SysVar"), ("signal", "Signal")]
                        .into_iter()
                        .map(|(value, label)| {
                            (
                                label.to_string(),
                                value == current,
                                MenuAction::PanelShellCmd(PanelShellAction::SetSetpointTarget(
                                    value.to_string(),
                                )),
                            )
                        })
                        .collect(),
                );
            }
            PanelShellAction::SetSetpointTarget(target) => {
                let before = self.panel_snapshot();
                if let Some(widget) = self.selected_widget_mut() {
                    widget.insert("target".into(), serde_json::json!(target));
                }
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::FrameProtocolMenu => {
                let current = match self.selected_widget_mut() {
                    Some(widget) => frame_value(widget, "protocol", "can"),
                    None => return,
                };
                self.open_dropdown(
                    [
                        ("can", "CAN"),
                        ("fr", "FlexRay"),
                        ("eth", "Ethernet"),
                        ("someip", "SOME/IP"),
                    ]
                    .into_iter()
                    .map(|(value, label)| {
                        (
                            label.to_string(),
                            value == current,
                            MenuAction::PanelShellCmd(PanelShellAction::SetFrameProtocol(
                                value.to_string(),
                            )),
                        )
                    })
                    .collect(),
                );
            }
            PanelShellAction::SetFrameProtocol(next) => {
                let before = self.panel_snapshot();
                if let Some(widget) = self.selected_widget_mut() {
                    let mut frame = serde_json::Map::new();
                    frame.insert("protocol".into(), serde_json::json!(next));
                    frame.insert("bus".into(), serde_json::json!(0));
                    frame.insert(
                        "data".into(),
                        serde_json::json!(if next == "someip" { "00000000" } else { "" }),
                    );
                    match next.as_str() {
                        "can" => {
                            frame.insert("id".into(), serde_json::json!(0x100));
                            frame.insert("extended".into(), serde_json::json!(false));
                        }
                        "fr" => {
                            frame.insert("slot".into(), serde_json::json!(1));
                        }
                        "eth" => {
                            frame.insert("frame".into(), serde_json::json!(""));
                        }
                        _ => {
                            frame.insert("service".into(), serde_json::json!(0));
                            frame.insert("method".into(), serde_json::json!(0));
                            frame.insert("client".into(), serde_json::json!(0));
                            frame.insert("session".into(), serde_json::json!(0));
                            frame.insert("messageType".into(), serde_json::json!(2));
                        }
                    }
                    widget.insert("frame".into(), serde_json::Value::Object(frame));
                    widget.insert("action".into(), serde_json::json!("send"));
                }
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::FrameEncodingMenu => {
                let current = match self.selected_widget_mut() {
                    Some(widget) => frame_value(widget, "encoding", "hex"),
                    None => return,
                };
                self.open_dropdown(
                    [("hex", "Hex"), ("physical", "Physical")]
                        .into_iter()
                        .map(|(value, label)| {
                            (
                                label.to_string(),
                                value == current,
                                MenuAction::PanelShellCmd(PanelShellAction::SetFrameEncoding(
                                    value.to_string(),
                                )),
                            )
                        })
                        .collect(),
                );
            }
            PanelShellAction::SetFrameEncoding(encoding) => {
                let before = self.panel_snapshot();
                if let Some(widget) = self.selected_widget_mut() {
                    set_frame_value(
                        widget,
                        "encoding",
                        (encoding == "physical").then(|| serde_json::json!(encoding)),
                    );
                }
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::BandSetMenu => {
                let Some(widget) = self.panel_selected_widget() else {
                    return;
                };
                let current = widget_band_set(&self.session, &widget)
                    .map(|set| set.id.clone())
                    .unwrap_or_default();
                let mut options = vec![(
                    "No bands".to_string(),
                    current.is_empty(),
                    MenuAction::PanelShellCmd(PanelShellAction::SetBandSet(String::new())),
                )];
                for set in self.session.band_sets.clone() {
                    let active = current == set.id;
                    options.push((
                        format!("{}  [{}]", set.name, set.id),
                        active,
                        MenuAction::PanelShellCmd(PanelShellAction::SetBandSet(set.id)),
                    ));
                }
                self.open_dropdown(options);
            }
            PanelShellAction::SetBandSet(id) => {
                let before = self.panel_snapshot();
                let kind = self
                    .selected_widget_mut()
                    .map(|widget| widget_str(widget, "kind").to_string())
                    .unwrap_or_default();
                if let Some(widget) = self.selected_widget_mut() {
                    let key = panel_band_key(&kind);
                    let other = if key == "bandSet" {
                        "levelSet"
                    } else {
                        "bandSet"
                    };
                    if id.is_empty() {
                        widget.remove(key);
                    } else {
                        widget.insert(key.into(), serde_json::json!(id));
                    }
                    widget.remove(other);
                }
                save_panel_book(&mut self.session, &self.ui);
                self.record_panel_change(before);
            }
            PanelShellAction::PickSource => {
                if let Some(widget) = self.panel_selected_widget() {
                    let id = widget_str(&widget, "id").to_string();
                    let target = if matches!(widget_str(&widget, "kind"), "value" | "bar") {
                        super::app::PickTarget::PanelSources(id)
                    } else {
                        super::app::PickTarget::PanelSource(id)
                    };
                    self.open_picker(target);
                }
            }
            PanelShellAction::PickSysvar => {
                if let Some(widget) = self.panel_selected_widget() {
                    let id = widget_str(&widget, "id").to_string();
                    self.open_picker(super::app::PickTarget::PanelSysvar(id));
                }
            }
            PanelShellAction::Undo => self.undo_panel(false),
            PanelShellAction::Redo => self.undo_panel(true),
            PanelShellAction::CopyWidget => self.copy_panel_widget(),
            PanelShellAction::PasteWidget => self.paste_panel_widget(),
            PanelShellAction::Export => {
                let Some(page) = self.ui.panel_book.active().cloned() else {
                    return;
                };
                let value = export_page_value(&page);
                let json = serde_json::to_string_pretty(&value).unwrap_or_default();
                let initial = format!(
                    "{}.rxpanel",
                    page.name
                        .trim()
                        .to_lowercase()
                        .chars()
                        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
                        .collect::<String>()
                        .trim_matches('-')
                );
                let initial = if initial == ".rxpanel" {
                    "panel.rxpanel".to_string()
                } else {
                    initial
                };
                let Some(path) = NativeApp::pick_save_path_owner(
                    self.ui.window_handle,
                    "Export Panel page",
                    &initial,
                    "rxpanel",
                ) else {
                    return;
                };
                match std::fs::write(&path, json) {
                    Ok(()) => {
                        self.ui.panel_notice = format!("page exported: {}", path.to_string_lossy());
                    }
                    Err(error) => {
                        self.ui.panel_notice = format!("panel export failed: {error}");
                    }
                }
            }
            PanelShellAction::Import => {
                let Some(path) = NativeApp::pick_open_path_owner(
                    self.ui.window_handle,
                    "Import Panel page",
                    vec![("Panel page (*.rxpanel)", "*.rxpanel")],
                ) else {
                    return;
                };
                let text = match std::fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(error) => {
                        self.ui.panel_notice = format!("panel import failed: {error}");
                        return;
                    }
                };
                let raw: serde_json::Value = match serde_json::from_str(&text) {
                    Ok(value) => value,
                    Err(error) => {
                        self.ui.panel_notice = format!("panel import failed: {error}");
                        return;
                    }
                };
                let index = self.ui.panel_book.pages.len();
                let before = self.panel_snapshot();
                match parse_import_page(&raw, index) {
                    Ok(mut page) => {
                        let mut n = self.ui.panel_book.pages.len() + 1;
                        while self
                            .ui
                            .panel_book
                            .pages
                            .iter()
                            .any(|existing| existing.id == format!("page{n}"))
                        {
                            n += 1;
                        }
                        page.id = format!("page{n}");
                        let base = page.name.clone();
                        let mut suffix = 2;
                        while self
                            .ui
                            .panel_book
                            .pages
                            .iter()
                            .any(|existing| existing.name == page.name)
                        {
                            page.name = format!("{base} {suffix}");
                            suffix += 1;
                        }
                        self.ui.panel_book.active_id = page.id.clone();
                        self.ui.panel_book.pages.push(page);
                        self.ui.panel_selected = None;
                        self.ui.panel_edit = false;
                        save_panel_book(&mut self.session, &self.ui);
                        self.record_panel_change(before);
                        self.ui.panel_notice = "page imported".into();
                    }
                    Err(error) => {
                        self.ui.panel_notice = error;
                    }
                }
            }
            PanelShellAction::WidgetPress(id) => {
                self.press_panel_widget(&id);
            }
            PanelShellAction::StartInput(_) => {}
        }
    }

    fn panel_snapshot(&self) -> (PanelBook, Option<String>) {
        (self.ui.panel_book.clone(), self.ui.panel_selected.clone())
    }

    fn record_panel_change(&mut self, before: (PanelBook, Option<String>)) {
        if self.panel_snapshot() != before {
            self.ui.panel_undo.push(before);
            if self.ui.panel_undo.len() > 64 {
                self.ui.panel_undo.remove(0);
            }
            self.ui.panel_redo.clear();
        }
    }

    fn restore_panel_snapshot(&mut self, snapshot: (PanelBook, Option<String>)) {
        self.ui.panel_book = snapshot.0;
        self.ui.panel_selected = snapshot.1.filter(|id| {
            self.ui.panel_book.active().is_some_and(|page| {
                page.widgets
                    .iter()
                    .any(|widget| widget_str(widget, "id") == id.as_str())
            })
        });
        self.ui.panel_input = None;
        self.ui.panel_drag = None;
        self.ui.panel_add_select.close();
        self.ui.panel_add_select.set_selected(None);
        self.ui.panel_add_popup = None;
        save_panel_book(&mut self.session, &self.ui);
    }

    fn undo_panel(&mut self, redo: bool) {
        let (source, target) = if redo {
            (&mut self.ui.panel_redo, &mut self.ui.panel_undo)
        } else {
            (&mut self.ui.panel_undo, &mut self.ui.panel_redo)
        };
        let Some(snapshot) = source.pop() else {
            self.ui.panel_notice = if redo {
                "Nothing to redo".into()
            } else {
                "Nothing to undo".into()
            };
            return;
        };
        let current = (self.ui.panel_book.clone(), self.ui.panel_selected.clone());
        target.push(current);
        if target.len() > 64 {
            target.remove(0);
        }
        self.restore_panel_snapshot(snapshot);
        self.ui.panel_notice = if redo { "Redo" } else { "Undo" }.into();
    }

    fn copy_panel_widget(&mut self) {
        let Some(widget) = self.panel_selected_widget() else {
            self.ui.panel_notice = "Select a control to copy".into();
            return;
        };
        self.ui.panel_clipboard = Some(widget);
        self.ui.panel_notice = "Copied control".into();
    }

    fn paste_panel_widget(&mut self) {
        let Some(clipboard) = self.ui.panel_clipboard.clone() else {
            self.ui.panel_notice = "Clipboard is empty".into();
            return;
        };
        let before = self.panel_snapshot();
        let Some(page) = self.ui.panel_book.active_mut() else {
            return;
        };
        let kind = widget_str(&clipboard, "kind").to_string();
        let Some((kind_code, _, _, _, _, _)) = kind_spec(&kind) else {
            self.ui.panel_notice = "Clipboard control type is unknown".into();
            return;
        };
        let mut count = page
            .widgets
            .iter()
            .filter(|existing| widget_str(existing, "kind") == kind_code)
            .count()
            + 1;
        while page
            .widgets
            .iter()
            .any(|existing| widget_str(existing, "id") == format!("{kind_code}{count}"))
        {
            count += 1;
        }
        let id = format!("{kind_code}{count}");
        let mut copy = clipboard;
        copy.insert("id".into(), serde_json::json!(id));
        let w = widget_u16(&copy, "w", 1);
        let h = widget_u16(&copy, "h", 1);
        let x = (widget_u16(&copy, "x", 0) + 2).min(page.width.saturating_sub(w));
        let y = (widget_u16(&copy, "y", 0) + 2).min(page.height.saturating_sub(h));
        set_widget_num(&mut copy, "x", f64::from(x));
        set_widget_num(&mut copy, "y", f64::from(y));
        page.widgets.push(copy);
        self.ui.panel_selected = Some(id);
        save_panel_book(&mut self.session, &self.ui);
        self.record_panel_change(before);
        self.ui.panel_notice = "Pasted control".into();
    }

    pub(super) fn set_panel_widget_source(&mut self, widget_id: &str, source: &str) -> bool {
        let before = self.panel_snapshot();
        let previous = self
            .ui
            .panel_book
            .active()
            .and_then(|page| {
                page.widgets
                    .iter()
                    .find(|widget| widget_str(widget, "id") == widget_id)
            })
            .map(|widget| widget_str(widget, "source").to_string())
            .unwrap_or_default();
        let mut changed = false;
        if let Some(page) = self.ui.panel_book.active_mut()
            && let Some(widget) = page
                .widgets
                .iter_mut()
                .find(|widget| widget_str(widget, "id") == widget_id)
        {
            set_widget_str(widget, "source", source);
            changed = true;
        }
        if changed {
            self.ui.panel_selected = Some(widget_id.to_string());
            save_panel_book(&mut self.session, &self.ui);
            self.record_panel_change(before);
            if !previous.trim().is_empty()
                && previous != source
                && !previous.starts_with("sysvar:")
                && !previous.starts_with("derived:")
                && let Some(key) = self.session.resolve_key_text(previous.trim())
            {
                self.session.prune_signal(&key);
            }
            if !source.trim().is_empty()
                && !source.starts_with("sysvar:")
                && !source.starts_with("derived:")
                && let Some(key) = self.session.resolve_key_text(source.trim())
            {
                self.session.subscribe(key);
            }
            self.ui.panel_notice = "Source updated".into();
        }
        changed
    }

    /// Stores the ordered multi-source list for a Panel Value/Bar display
    /// widget. Each source is drawn as a two-row block, stacked by widget height.
    pub(super) fn set_panel_widget_sources(&mut self, widget_id: &str, sources: &[String]) -> bool {
        let before = self.panel_snapshot();
        let previous = self
            .ui
            .panel_book
            .active()
            .and_then(|page| {
                page.widgets
                    .iter()
                    .find(|widget| widget_str(widget, "id") == widget_id)
            })
            .map(widget_sources)
            .unwrap_or_default();
        let mut changed = false;
        if let Some(page) = self.ui.panel_book.active_mut()
            && let Some(widget) = page
                .widgets
                .iter_mut()
                .find(|widget| widget_str(widget, "id") == widget_id)
        {
            set_widget_sources(widget, sources);
            changed = true;
        }
        if changed {
            self.ui.panel_selected = Some(widget_id.to_string());
            save_panel_book(&mut self.session, &self.ui);
            self.record_panel_change(before);
            for old in &previous {
                if sources.contains(old) {
                    continue;
                }
                let old = old.trim();
                if old.is_empty() || old.starts_with("sysvar:") || old.starts_with("derived:") {
                    continue;
                }
                if let Some(key) = self.session.resolve_key_text(old) {
                    self.session.prune_signal(&key);
                }
            }
            for source in sources {
                let source = source.trim();
                if source.is_empty()
                    || source.starts_with("sysvar:")
                    || source.starts_with("derived:")
                {
                    continue;
                }
                if let Some(key) = self.session.resolve_key_text(source) {
                    self.session.subscribe(key);
                }
            }
            self.ui.panel_notice = if sources.len() > 1 {
                "Sources updated".into()
            } else {
                "Source updated".into()
            };
        }
        changed
    }

    pub(super) fn set_panel_widget_sysvar(&mut self, widget_id: &str, sysvar: &str) -> bool {
        let before = self.panel_snapshot();
        let mut changed = false;
        if let Some(page) = self.ui.panel_book.active_mut()
            && let Some(widget) = page
                .widgets
                .iter_mut()
                .find(|widget| widget_str(widget, "id") == widget_id)
        {
            set_widget_str(widget, "sysvar", sysvar);
            changed = true;
        }
        if changed {
            self.ui.panel_selected = Some(widget_id.to_string());
            save_panel_book(&mut self.session, &self.ui);
            self.record_panel_change(before);
            self.ui.panel_notice = "SysVar updated".into();
        }
        changed
    }

    fn selected_widget_mut(&mut self) -> Option<&mut serde_json::Map<String, serde_json::Value>> {
        let id = self.ui.panel_selected.clone()?;
        let page = self.ui.panel_book.active_mut()?;
        page.widgets
            .iter_mut()
            .find(|widget| widget_str(widget, "id") == id.as_str())
    }

    fn panel_feedback(&mut self, text: impl Into<String>, slot_mode: bool) {
        let text = text.into();
        if slot_mode {
            self.session.status = text.clone();
        }
        self.ui.panel_notice = text;
    }

    fn press_panel_widget(&mut self, id: &str) {
        self.press_panel_widget_on_page(None, None, id);
    }

    pub(super) fn press_panel_widget_on_page(
        &mut self,
        page: Option<usize>,
        slot: Option<SlotId>,
        id: &str,
    ) {
        let page_ref = match page {
            Some(index) => self.ui.panel_book.pages.get(index),
            None => self.ui.panel_book.active(),
        };
        let Some(widget) = page_ref
            .and_then(|page| {
                page.widgets
                    .iter()
                    .find(|widget| widget_str(widget, "id") == id)
            })
            .cloned()
        else {
            return;
        };
        let slot_mode = slot.is_some();
        let kind = widget_str(&widget, "kind").to_string();
        match kind.as_str() {
            "button" => match widget_str(&widget, "action") {
                "script" => {
                    let name = widget_str(&widget, "script").trim().to_string();
                    if name.is_empty() {
                        self.panel_feedback("script action needs a handler name", slot_mode);
                        return;
                    }
                    let value = widget.get("argument").and_then(|v| v.as_f64());
                    self.session.send(BusCommand::PanelAction { name, value });
                    self.panel_feedback("Action sent", slot_mode);
                }
                "send" => match send_widget_frame(&mut self.session, &widget) {
                    Ok(()) => self.panel_feedback("Action sent", slot_mode),
                    Err(error) => self.panel_feedback(error, slot_mode),
                },
                _ => {
                    self.panel_feedback("Button has no action configured", slot_mode);
                }
            },
            "toggle" => {
                let reference = widget_str(&widget, "sysvar").trim().to_string();
                let Some((namespace, name)) = parse_sysvar_ref(&reference) else {
                    self.panel_feedback("toggle needs ns::name sysvar", slot_mode);
                    return;
                };
                let current = self
                    .session
                    .snap
                    .sysvars
                    .iter()
                    .find(|view| view.def.namespace == namespace && view.def.name == name)
                    .map(|view| view.value != 0.0)
                    .unwrap_or(false);
                self.session.send(BusCommand::SetSysVar {
                    namespace: namespace.to_string(),
                    name: name.to_string(),
                    value: if current { 0.0 } else { 1.0 },
                });
                let notice = if current {
                    "Switched off"
                } else {
                    "Switched on"
                };
                self.panel_feedback(notice, slot_mode);
            }
            "setpoint" => {
                let current = if widget_str(&widget, "target") == "signal" {
                    resolve_source(&self.session, widget_str(&widget, "source")).value
                } else {
                    parse_sysvar_ref(widget_str(&widget, "sysvar"))
                        .and_then(|(namespace, name)| {
                            self.session.snap.sysvars.iter().find(|view| {
                                view.def.namespace == namespace && view.def.name == name
                            })
                        })
                        .map(|view| view.value)
                };
                self.ui.panel_input_slot = slot;
                self.ui.panel_input_page = page;
                self.ui.panel_input = Some((
                    PanelInput::SetpointValue(id.to_string()),
                    TextInputState::with_text(format_value(current, 3).trim_end_matches('0')),
                ));
            }
            _ => {}
        }
    }

    pub(super) fn commit_panel_setpoint(&mut self) -> bool {
        let Some((PanelInput::SetpointValue(id), input)) = self.ui.panel_input.as_ref() else {
            return true;
        };
        let id = id.clone();
        let text = input.text().to_string();
        let slot_mode = self.ui.panel_input_slot.is_some();
        let page_index = self.ui.panel_input_page;
        let value = match text.trim().parse::<f64>() {
            Ok(value) if value.is_finite() => value,
            _ => {
                self.panel_feedback("value must be a number", slot_mode);
                return false;
            }
        };
        let widget = match page_index {
            Some(index) => self.ui.panel_book.pages.get(index),
            None => self.ui.panel_book.active(),
        }
        .and_then(|page| {
            page.widgets
                .iter()
                .find(|widget| widget_str(widget, "id") == id.as_str())
        })
        .cloned();
        let Some(widget) = widget else {
            return false;
        };
        let notice = if widget_str(&widget, "target") == "signal" {
            let source = widget_str(&widget, "source").trim();
            let Some(key) = self
                .session
                .resolve_key_text(source)
                .or_else(|| crate::observe::SigKey::from_text(source))
            else {
                self.panel_feedback("setpoint needs a writable signal source", slot_mode);
                return false;
            };
            self.session
                .send(BusCommand::PanelWriteSignal { key, value });
            "Value written"
        } else {
            let Some((namespace, name)) = parse_sysvar_ref(widget_str(&widget, "sysvar")) else {
                self.panel_feedback("setpoint needs ns::name sysvar", slot_mode);
                return false;
            };
            self.session.send(BusCommand::SetSysVar {
                namespace: namespace.to_string(),
                name: name.to_string(),
                value,
            });
            "Value updated"
        };
        let action = widget_str(&widget, "panelAction").trim().to_string();
        if !action.is_empty() {
            self.session.send(BusCommand::PanelAction {
                name: action,
                value: Some(value),
            });
        }
        self.ui.panel_input = None;
        self.ui.panel_input_slot = None;
        self.ui.panel_input_page = None;
        self.panel_feedback(notice, slot_mode);
        true
    }
}

fn frame_value(
    widget: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    default: &str,
) -> String {
    widget
        .get("frame")
        .and_then(|v| v.get(key))
        .map(|v| match v {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Number(number) => number.to_string(),
            serde_json::Value::Bool(value) => value.to_string(),
            _ => String::new(),
        })
        .unwrap_or_else(|| default.to_string())
}

fn frame_target_text(widget: &serde_json::Map<String, serde_json::Value>) -> String {
    let protocol = frame_value(widget, "protocol", "can");
    match protocol.as_str() {
        "can" => widget
            .get("frame")
            .and_then(|v| v.get("id"))
            .and_then(|v| v.as_u64())
            .map(|id| format!("{id:X}"))
            .unwrap_or_else(|| "100".into()),
        "fr" => frame_value(widget, "slot", "1"),
        "eth" => frame_value(widget, "frame", ""),
        _ => widget
            .get("frame")
            .and_then(|v| v.get("service"))
            .and_then(|v| v.as_u64())
            .map(|value| format!("{value:X}"))
            .unwrap_or_else(|| "0".into()),
    }
}

fn set_frame_value(
    widget: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    value: Option<serde_json::Value>,
) {
    let frame = widget
        .entry("frame".to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !frame.is_object() {
        *frame = serde_json::json!({});
    }
    if let Some(object) = frame.as_object_mut() {
        match value {
            Some(value) => {
                object.insert(key.to_string(), value);
            }
            None => {
                object.remove(key);
            }
        }
    }
}

fn parse_geom(text: &str, min: u16, max: u16) -> Result<u16, String> {
    let value = text
        .trim()
        .parse::<u16>()
        .map_err(|_| "geometry must be a whole number of cells".to_string())?;
    if value < min || value > max {
        return Err(format!("value must be {min}..{max}"));
    }
    Ok(value)
}

fn send_widget_frame(
    session: &mut Session,
    widget: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    let frame = widget
        .get("frame")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "Pick the frame this button sends".to_string())?;
    validate_frame(widget.get("frame"))
        .map_err(|_| "Send message needs a valid bus, ID and hex data".to_string())?;
    let protocol = frame.get("protocol").and_then(|v| v.as_str()).unwrap_or("");
    let bus = frame
        .get("bus")
        .or_else(|| frame.get("channel"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        .max(0.0) as u8;
    let physical = frame
        .get("encoding")
        .and_then(|v| v.as_str())
        .is_some_and(|encoding| encoding == "physical");
    let signals = if physical {
        parse_signal_values(frame.get("signals").and_then(|v| v.as_str()).unwrap_or(""))?
    } else {
        BTreeMap::new()
    };
    let data = if physical {
        Vec::new()
    } else {
        parse_hex_data(frame.get("data").and_then(|v| v.as_str()).unwrap_or(""))?
    };
    if data.len() > 2048 {
        return Err("Data must be at most 2048 bytes".into());
    }
    match protocol {
        "can" => {
            let id = frame.get("id").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let extended = frame
                .get("extended")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            session.send(BusCommand::PanelSendFrame {
                channel: bus,
                id,
                extended,
                data,
                physical,
                signals,
            });
        }
        "fr" => {
            let slot = frame.get("slot").and_then(|v| v.as_u64()).unwrap_or(1) as u16;
            session.send(BusCommand::PanelSendFrFrame {
                bus,
                slot,
                data,
                physical,
                signals,
            });
        }
        "eth" => {
            let frame_name = frame
                .get("frame")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            session.send(BusCommand::PanelSendEthFrame {
                bus,
                frame: frame_name,
                data,
                physical: false,
                signals: BTreeMap::new(),
            });
        }
        "someip" => {
            let number = |key: &str| frame.get(key).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            session.send(BusCommand::PanelSendSomeIp {
                bus,
                service: number("service") as u16,
                method: number("method") as u16,
                client: number("client") as u16,
                session: number("session") as u16,
                message_type: number("messageType") as u8,
                data,
                values: BTreeMap::new(),
                texts: BTreeMap::new(),
                transport: frame
                    .get("transport")
                    .and_then(|v| v.as_str())
                    .unwrap_or("udp")
                    .to_string(),
                host: frame
                    .get("host")
                    .and_then(|v| v.as_str())
                    .unwrap_or("127.0.0.1")
                    .to_string(),
                port: frame.get("port").and_then(|v| v.as_u64()).unwrap_or(30490) as u16,
            });
        }
        _ => return Err("unknown frame protocol".into()),
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub(super) enum PanelShellAction {
    EditToggle,
    SelectPage(String),
    PageNew,
    PageDuplicate,
    PageDelete,
    RenamePage,
    OpenAddMenu,
    AddWidgetKind(String),
    SelectWidget(String),
    DeleteWidget,
    DuplicateWidget,
    ButtonActionMenu,
    SetButtonAction(String),
    SetpointTargetMenu,
    SetSetpointTarget(String),
    FrameProtocolMenu,
    SetFrameProtocol(String),
    FrameEncodingMenu,
    SetFrameEncoding(String),
    BandSetMenu,
    SetBandSet(String),
    PickSource,
    PickSysvar,
    Undo,
    Redo,
    CopyWidget,
    PasteWidget,
    Export,
    Import,
    WidgetPress(String),
    StartInput(PanelInput),
}

fn panel_source_display(
    app: &Session,
    widget: &serde_json::Map<String, serde_json::Value>,
) -> String {
    let sources = widget_sources(widget);
    let raw = sources.first().map(String::as_str).unwrap_or("").trim();
    if raw.is_empty() {
        return "none".to_string();
    }
    let mut display = if let Some(rest) = raw.strip_prefix("sysvar:") {
        format!("SysVar {rest}")
    } else if let Some(rest) = raw.strip_prefix("derived:") {
        let name = app
            .derived_defs
            .iter()
            .find(|def| def.id == rest || def.name == rest)
            .map(|def| def.name.clone())
            .unwrap_or_else(|| rest.to_string());
        format!("Derived {name}")
    } else if let Some(key) = crate::observe::SigKey::from_text(raw) {
        let (name, bus, path, _) = model::signal_display_meta(app, &key);
        if !bus.is_empty() && !name.is_empty() {
            if path.is_empty() {
                format!("{bus} {name}")
            } else {
                format!("{bus} {path} {name}")
            }
        } else {
            raw.to_string()
        }
    } else {
        raw.to_string()
    };
    if sources.len() > 1 {
        display.push_str(&format!(" (+{})", sources.len() - 1));
    }
    display
}

fn source_short_label(app: &Session, source: &str) -> String {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(rest) = trimmed.strip_prefix("sysvar:") {
        return rest.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("derived:") {
        return app
            .derived_defs
            .iter()
            .find(|def| def.id == rest || def.name == rest)
            .map(|def| def.name.clone())
            .unwrap_or_else(|| rest.to_string());
    }
    if let Some(key) = crate::observe::SigKey::from_text(trimmed) {
        let name = key.name();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    trimmed.to_string()
}

fn panel_sysvar_display(widget: &serde_json::Map<String, serde_json::Value>) -> String {
    let raw = widget_str(widget, "sysvar").trim();
    if raw.is_empty() {
        "none".to_string()
    } else {
        raw.to_string()
    }
}

fn panel_band_key(kind: &str) -> &'static str {
    if kind == "value" {
        "bandSet"
    } else {
        "levelSet"
    }
}

fn panel_band_label(app: &Session, widget: &serde_json::Map<String, serde_json::Value>) -> String {
    let id = widget_str(widget, "bandSet").trim().to_string();
    let id = if id.is_empty() {
        widget_str(widget, "levelSet").trim().to_string()
    } else {
        id
    };
    if id.is_empty() {
        return "none".to_string();
    }
    app.band_sets
        .iter()
        .find(|set| set.id == id)
        .map(|set| set.name.clone())
        .unwrap_or(id)
}

fn widget_band_set<'a>(
    app: &'a Session,
    widget: &serde_json::Map<String, serde_json::Value>,
) -> Option<&'a crate::band::BandSet> {
    let id = [
        widget_str(widget, "bandSet"),
        widget_str(widget, "levelSet"),
    ]
    .into_iter()
    .find(|id| !id.trim().is_empty())?;
    app.band_sets.iter().find(|set| set.id == id)
}

fn band_slot_for_value(
    app: &Session,
    widget: &serde_json::Map<String, serde_json::Value>,
    value: f64,
) -> Option<usize> {
    let set = widget_band_set(app, widget)?;
    let index = crate::band::band_index(&set.bands, value)?;
    Some(
        set.bands
            .get(index)
            .and_then(|band| band.color)
            .map(usize::from)
            .unwrap_or(index),
    )
}

fn inspector_fields(
    app: &Session,
    widget: &serde_json::Map<String, serde_json::Value>,
    _page: &PanelPage,
) -> Vec<(String, InspectorControl)> {
    let kind = widget_str(widget, "kind");
    let mut rows: Vec<(String, InspectorControl)> = vec![
        ("Label".into(), InspectorControl::Text(PanelInput::Label)),
        ("X".into(), InspectorControl::Text(PanelInput::PosX)),
        ("Y".into(), InspectorControl::Text(PanelInput::PosY)),
        ("W".into(), InspectorControl::Text(PanelInput::SizeW)),
        ("H".into(), InspectorControl::Text(PanelInput::SizeH)),
    ];
    match kind {
        "value" => {
            rows.push((
                "Sources".into(),
                InspectorControl::Select(
                    panel_source_display(app, widget),
                    PanelShellAction::PickSource,
                ),
            ));
            rows.push(("Digits".into(), InspectorControl::Text(PanelInput::Digits)));
            rows.push((
                "Band set".into(),
                InspectorControl::Select(
                    panel_band_label(app, widget),
                    PanelShellAction::BandSetMenu,
                ),
            ));
        }
        "lamp" => {
            rows.push((
                "Source".into(),
                InspectorControl::Select(
                    panel_source_display(app, widget),
                    PanelShellAction::PickSource,
                ),
            ));
            rows.push((
                "Threshold".into(),
                InspectorControl::Text(PanelInput::Threshold),
            ));
            rows.push(("Color".into(), InspectorControl::Text(PanelInput::Color)));
            rows.push((
                "Level set".into(),
                InspectorControl::Select(
                    panel_band_label(app, widget),
                    PanelShellAction::BandSetMenu,
                ),
            ));
        }
        "bar" => {
            rows.push((
                "Sources".into(),
                InspectorControl::Select(
                    panel_source_display(app, widget),
                    PanelShellAction::PickSource,
                ),
            ));
            rows.push(("Min".into(), InspectorControl::Text(PanelInput::Min)));
            rows.push(("Max".into(), InspectorControl::Text(PanelInput::Max)));
            rows.push(("Digits".into(), InspectorControl::Text(PanelInput::Digits)));
            rows.push((
                "Level set".into(),
                InspectorControl::Select(
                    panel_band_label(app, widget),
                    PanelShellAction::BandSetMenu,
                ),
            ));
        }
        "toggle" => {
            rows.push((
                "Sysvar".into(),
                InspectorControl::Select(
                    panel_sysvar_display(widget),
                    PanelShellAction::PickSysvar,
                ),
            ));
        }
        "setpoint" => {
            rows.push((
                "Target".into(),
                InspectorControl::Select(
                    if widget_str(widget, "target") == "signal" {
                        "signal".into()
                    } else {
                        "sysvar".into()
                    },
                    PanelShellAction::SetpointTargetMenu,
                ),
            ));
            rows.push((
                "Sysvar".into(),
                InspectorControl::Select(
                    panel_sysvar_display(widget),
                    PanelShellAction::PickSysvar,
                ),
            ));
            rows.push((
                "Source".into(),
                InspectorControl::Select(
                    panel_source_display(app, widget),
                    PanelShellAction::PickSource,
                ),
            ));
            rows.push(("Digits".into(), InspectorControl::Text(PanelInput::Digits)));
            rows.push(("Step".into(), InspectorControl::Text(PanelInput::Step)));
            rows.push((
                "Action".into(),
                InspectorControl::Text(PanelInput::PanelShellAction),
            ));
        }
        "button" => {
            rows.push((
                "Action".into(),
                InspectorControl::Select(
                    widget_str(widget, "action").to_string(),
                    PanelShellAction::ButtonActionMenu,
                ),
            ));
            if widget_str(widget, "action") == "script" {
                rows.push(("Script".into(), InspectorControl::Text(PanelInput::Script)));
                rows.push((
                    "Argument".into(),
                    InspectorControl::Text(PanelInput::Argument),
                ));
            }
            if widget_str(widget, "action") == "send" {
                rows.push((
                    "Protocol".into(),
                    InspectorControl::Select(
                        frame_value(widget, "protocol", "can"),
                        PanelShellAction::FrameProtocolMenu,
                    ),
                ));
                rows.push(("Bus".into(), InspectorControl::Text(PanelInput::FrameBus)));
                rows.push(match frame_value(widget, "protocol", "can").as_str() {
                    "can" => (
                        "ID (hex)".into(),
                        InspectorControl::Text(PanelInput::FrameTarget),
                    ),
                    "fr" => (
                        "Slot".into(),
                        InspectorControl::Text(PanelInput::FrameTarget),
                    ),
                    "eth" => (
                        "Frame".into(),
                        InspectorControl::Text(PanelInput::FrameTarget),
                    ),
                    _ => (
                        "Service (hex)".into(),
                        InspectorControl::Text(PanelInput::FrameTarget),
                    ),
                });
                let protocol = frame_value(widget, "protocol", "can");
                if matches!(protocol.as_str(), "can" | "fr") {
                    let encoding = if frame_value(widget, "encoding", "hex") == "physical" {
                        "physical"
                    } else {
                        "hex"
                    };
                    rows.push((
                        "Encoding".into(),
                        InspectorControl::Select(
                            encoding.to_string(),
                            PanelShellAction::FrameEncodingMenu,
                        ),
                    ));
                    if encoding == "physical" {
                        rows.push((
                            "Signals".into(),
                            InspectorControl::Text(PanelInput::FrameSignals),
                        ));
                    } else {
                        rows.push((
                            "Data hex".into(),
                            InspectorControl::Text(PanelInput::FrameData),
                        ));
                    }
                } else {
                    rows.push((
                        "Data hex".into(),
                        InspectorControl::Text(PanelInput::FrameData),
                    ));
                }
            }
        }
        _ => {}
    }
    rows
}

enum InspectorControl {
    Text(PanelInput),
    Select(String, PanelShellAction),
}

fn draw_p_action_button(
    hits: &mut Vec<(Rect, Hit)>,
    view: &mut View<'_>,
    rect: Rect,
    label: &str,
    style: Style,
    action: PanelShellAction,
    enabled: bool,
) {
    if rect.is_empty() {
        return;
    }
    super::theme::render_button(view, rect, label, style, enabled);
    hits.push((rect, Hit::Panel(action)));
}

#[allow(clippy::too_many_arguments)]
fn draw_p_field(
    view: &mut View<'_>,
    rect: Rect,
    ui: &mut Ui,
    input: PanelInput,
    display: &str,
    placeholder: bool,
    p: &Palette,
    ticks: u64,
    hits: &mut Vec<(Rect, Hit)>,
) {
    if rect.is_empty() {
        return;
    }
    let active = ui
        .panel_input
        .as_ref()
        .is_some_and(|(key, _)| *key == input);
    if active && let Some((_, state)) = ui.panel_input.as_mut() {
        let options = TextInputOptions::default()
            .styles(
                Style::new().fg(p.text),
                Style::new().fg(p.strong).bg(p.accent_bg),
                Style::new().fg(p.dim),
                primary_style(p),
            )
            .background(Style::new().fg(p.text).bg(p.input));
        state.render(view, rect, ticks, &options);
        hits.push((rect, Hit::Panel(PanelShellAction::StartInput(input))));
        return;
    }
    view.fill_bg(rect, p.input);
    view.print(
        rect.x,
        rect.y,
        &TableState::clip_text(display, rect.w),
        Style::new()
            .fg(if placeholder { p.dim } else { p.text })
            .bg(p.input),
    );
    hits.push((rect, Hit::Panel(PanelShellAction::StartInput(input))));
}

struct PanelWidgetMode<'a> {
    edit: bool,
    selected: Option<&'a str>,
    /// `(slot, page index)` when the widgets are drawn inside a Standard
    /// workspace slot. `None` keeps the editable Panel page behaviour.
    slot: Option<(SlotId, usize)>,
}

#[allow(clippy::too_many_arguments)]
fn draw_panel_widgets(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    page: &PanelPage,
    canvas: Rect,
    p: &Palette,
    mode: PanelWidgetMode<'_>,
    hits: &mut Vec<(Rect, Hit)>,
) {
    for widget in &page.widgets {
        let rect = widget_rect(widget, canvas).intersect(canvas);
        if rect.w < 1 || rect.h < 1 {
            continue;
        }
        let id = widget_str(widget, "id");
        let kind = widget_str(widget, "kind");
        let label = widget_str(widget, "label");
        let selected = mode.selected == Some(id);
        let base = if selected {
            Style::new().fg(p.strong).bg(p.selection_row).bold()
        } else {
            Style::new().fg(p.text).bg(p.panel_alt)
        };
        view.fill_char(rect, ' ', base);
        view.outline(rect, Line::thin(if selected { p.accent } else { p.border }));
        let text_style = if selected {
            Style::new().fg(p.strong).bg(p.selection_row).bold()
        } else {
            st(p.text)
        };
        match kind {
            "button" => {
                let text = if !label.is_empty() {
                    label.to_string()
                } else {
                    match widget_str(widget, "action") {
                        "send" => "Send".into(),
                        "script" if !widget_str(widget, "script").is_empty() => {
                            widget_str(widget, "script").to_string()
                        }
                        _ => "Button".into(),
                    }
                };
                let clipped = TableState::clip_text(&text, rect.w.saturating_sub(2));
                view.print(
                    rect.x + rect.w.saturating_sub(clipped.len() as u16) / 2,
                    rect.y + rect.h / 2,
                    &clipped,
                    text_style,
                );
            }
            "value" => {
                let sources = widget_sources(widget);
                let digits = widget_u16(widget, "digits", 1);
                let value_bg = if selected {
                    p.selection_row
                } else {
                    p.panel_alt
                };
                let multi = sources.len() > 1;
                let display_sources: Vec<String> = if sources.is_empty() {
                    vec![String::new()]
                } else {
                    sources
                };
                if rect.h < 2 {
                    let source = resolve_source(app, display_sources[0].as_str());
                    let value_text = format!(
                        "{} {}",
                        format_display_value(source.value, digits, source.range),
                        source.unit
                    );
                    let value_color = source
                        .value
                        .and_then(|value| band_slot_for_value(app, widget, value))
                        .map(|slot| palette_color(p, slot as u16))
                        .unwrap_or(p.accent);
                    view.print(
                        rect.x + 1,
                        rect.y,
                        &TableState::clip_text(&value_text, rect.w.saturating_sub(2)),
                        Style::new().fg(value_color).bg(value_bg).bold(),
                    );
                } else {
                    let slots = (rect.h / 2) as usize;
                    for (slot, source_text) in display_sources.iter().take(slots).enumerate() {
                        let source = resolve_source(app, source_text);
                        let y = rect.y + (slot as u16) * 2;
                        let label_line = if multi {
                            source_short_label(app, source_text)
                        } else {
                            label.to_string()
                        };
                        let value_text = format!(
                            "{} {}",
                            format_display_value(source.value, digits, source.range),
                            source.unit
                        );
                        let value_color = source
                            .value
                            .and_then(|value| band_slot_for_value(app, widget, value))
                            .map(|slot| palette_color(p, slot as u16))
                            .unwrap_or(p.accent);
                        view.print(
                            rect.x + 1,
                            y,
                            &TableState::clip_text(&label_line, rect.w.saturating_sub(2)),
                            text_style,
                        );
                        view.print(
                            rect.x + 1,
                            y + 1,
                            &TableState::clip_text(&value_text, rect.w.saturating_sub(2)),
                            Style::new().fg(value_color).bg(value_bg).bold(),
                        );
                    }
                }
            }
            "lamp" => {
                let value = resolve_source(app, widget_str(widget, "source")).value;
                let threshold = widget_f64(widget, "threshold", 0.0);
                let (lit, color) = if widget_band_set(app, widget).is_some() {
                    match value.and_then(|value| band_slot_for_value(app, widget, value)) {
                        Some(slot) => (true, palette_color(p, slot as u16)),
                        None => (false, palette_color(p, widget_u16(widget, "color", 1))),
                    }
                } else {
                    (
                        value.is_some_and(|value| value >= threshold),
                        palette_color(p, widget_u16(widget, "color", 1)),
                    )
                };
                let dot = if lit { "●" } else { "○" };
                let line = format!(
                    "{dot} {}",
                    if label.is_empty() {
                        widget_str(widget, "source")
                    } else {
                        label
                    }
                );
                view.print(
                    rect.x + 1,
                    rect.y + rect.h / 2,
                    &TableState::clip_text(&line, rect.w.saturating_sub(2)),
                    if lit {
                        Style::new()
                            .fg(color)
                            .bg(if selected {
                                p.selection_row
                            } else {
                                p.panel_alt
                            })
                            .bold()
                    } else {
                        text_style
                    },
                );
            }
            "bar" => {
                let sources = widget_sources(widget);
                let min = widget_f64(widget, "min", 0.0);
                let max = widget_f64(widget, "max", 100.0);
                let digits = widget_u16(widget, "digits", 1);
                let track_w = rect.w.saturating_sub(2);
                let multi = sources.len() > 1;
                let display_sources: Vec<String> = if sources.is_empty() {
                    vec![String::new()]
                } else {
                    sources
                };
                let slots = if rect.h < 2 { 1 } else { (rect.h / 2) as usize };
                for (slot, source_text) in display_sources.iter().take(slots).enumerate() {
                    let source = resolve_source(app, source_text);
                    let y = rect.y + (slot as u16) * 2;
                    let ratio = source
                        .value
                        .filter(|_| max > min)
                        .map(|value| ((value - min) / (max - min)).clamp(0.0, 1.0))
                        .unwrap_or(0.0);
                    if rect.h >= 2 {
                        let label_text = if multi {
                            source_short_label(app, source_text)
                        } else if label.is_empty() {
                            "Bar".to_string()
                        } else {
                            label.to_string()
                        };
                        let head = format!(
                            "{}  {} {}",
                            label_text,
                            format_display_value(
                                source.value,
                                digits,
                                (max > min).then_some((min, max))
                            ),
                            source.unit
                        );
                        view.print(
                            rect.x + 1,
                            y,
                            &TableState::clip_text(&head, rect.w.saturating_sub(2)),
                            text_style,
                        );
                    }
                    if track_w > 0 {
                        let bar_color = source
                            .value
                            .and_then(|value| band_slot_for_value(app, widget, value))
                            .map(|slot| palette_color(p, slot as u16))
                            .unwrap_or(p.accent);
                        let track_y = if rect.h >= 2 { y + 1 } else { y };
                        BarStyle::new(Fill::new(p.border_soft), Fill::new(bar_color))
                            .inset(0.28)
                            .draw_progress(
                                view,
                                Rect::new(rect.x + 1, track_y, track_w, 1),
                                BarOrientation::Horizontal,
                                ratio as f32,
                            );
                    }
                }
            }
            "toggle" => {
                let reference = widget_str(widget, "sysvar");
                let on = parse_sysvar_ref(reference)
                    .and_then(|(namespace, name)| {
                        app.snap
                            .sysvars
                            .iter()
                            .find(|view| view.def.namespace == namespace && view.def.name == name)
                    })
                    .map(|view| view.value != 0.0)
                    .unwrap_or(false);
                let line = format!(
                    "{}  {}",
                    if label.is_empty() {
                        if reference.is_empty() {
                            "Toggle"
                        } else {
                            reference
                        }
                    } else {
                        label
                    },
                    if on { "ON" } else { "OFF" }
                );
                view.print(
                    rect.x + 1,
                    rect.y + rect.h / 2,
                    &TableState::clip_text(&line, rect.w.saturating_sub(2)),
                    if on {
                        Style::new()
                            .fg(p.accent)
                            .bg(if selected {
                                p.selection_row
                            } else {
                                p.panel_alt
                            })
                            .bold()
                    } else {
                        text_style
                    },
                );
            }
            "setpoint" => {
                let is_signal = widget_str(widget, "target") == "signal";
                let value = if is_signal {
                    resolve_source(app, widget_str(widget, "source")).value
                } else {
                    parse_sysvar_ref(widget_str(widget, "sysvar"))
                        .and_then(|(namespace, name)| {
                            app.snap.sysvars.iter().find(|view| {
                                view.def.namespace == namespace && view.def.name == name
                            })
                        })
                        .map(|view| view.value)
                };
                let editing_slot = mode.slot.is_some_and(|(slot, page_index)| {
                    ui.panel_input_slot == Some(slot)
                        && ui.panel_input_page == Some(page_index)
                        && ui.panel_input.as_ref().is_some_and(|(key, _)| {
                            matches!(key, PanelInput::SetpointValue(input_id) if input_id == id)
                        })
                });
                if editing_slot {
                    let ticks = ui.ticks;
                    if let Some((_, input)) = ui.panel_input.as_mut() {
                        let field = Rect::new(
                            rect.x + 1,
                            rect.y + rect.h / 2,
                            rect.w.saturating_sub(2).max(1),
                            1,
                        );
                        let options = TextInputOptions::default()
                            .styles(
                                Style::new().fg(p.text),
                                Style::new().fg(p.strong).bg(p.accent_bg),
                                Style::new().fg(p.dim),
                                primary_style(p),
                            )
                            .background(Style::new().fg(p.text).bg(p.panel_alt));
                        input.render(view, field, ticks, &options);
                    }
                } else {
                    let digits = widget_u16(widget, "digits", 1);
                    let line = format!(
                        "{}  {}",
                        if label.is_empty() { "Setpoint" } else { label },
                        format_value(value, digits)
                    );
                    view.print(
                        rect.x + 1,
                        rect.y + rect.h / 2,
                        &TableState::clip_text(&line, rect.w.saturating_sub(2)),
                        text_style,
                    );
                }
            }
            _ => {}
        }
        if mode.edit {
            hits.push((
                rect,
                Hit::Panel(PanelShellAction::SelectWidget(id.to_string())),
            ));
            if selected && rect.w > 0 && rect.h > 0 {
                let handle = Rect::new(rect.right() - 1, rect.bottom() - 1, 1, 1);
                view.print(handle.x, handle.y, "█", super::theme::resize_grip_style(p));
            }
        } else if matches!(kind, "button" | "toggle" | "setpoint") {
            if let Some((slot, page_index)) = mode.slot {
                hits.push((
                    rect,
                    Hit::SlotPanelWidget {
                        slot,
                        page: page_index,
                        id: id.to_string(),
                    },
                ));
            } else {
                hits.push((
                    rect,
                    Hit::Panel(PanelShellAction::WidgetPress(id.to_string())),
                ));
            }
        }
    }
}

/// Draws one Panel page inside a Standard workspace slot. No edit chrome, no
/// inspector, no scaling or scrolling: the page origin is the slot content's
/// top-left and anything outside the slot is clipped.
pub(super) fn draw_panel_page_slot(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    slot: SlotId,
    page_index: u32,
    content: Rect,
    p: &Palette,
) {
    if content.is_empty() {
        return;
    }
    let Some(page) = ui.panel_book.pages.get(page_index as usize).cloned() else {
        let text = " Panel page is missing ";
        let y = content.y + content.h / 2;
        let x = content.x + content.w.saturating_sub(text_width(text) as u16) / 2;
        view.print(x, y, &TableState::clip_text(text, content.w), st(p.muted));
        return;
    };
    view.fill_bg(content, p.panel);
    let mut hits = Vec::new();
    draw_panel_widgets(
        app,
        ui,
        view,
        &page,
        content,
        p,
        PanelWidgetMode {
            edit: false,
            selected: None,
            slot: Some((slot, page_index as usize)),
        },
        &mut hits,
    );
    ui.hits.extend(hits);
}

pub(super) fn draw_panel_shell(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    area: Rect,
    p: &Palette,
) {
    let ticks = ui.ticks;
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = primary_style(p);
    let accent = secondary_style(p);
    let danger = Style::new().fg(p.error).bg(p.button);
    let bold = Style::new().fg(p.strong).bold();
    let error_style = Style::new().fg(p.error).bold();
    ui.panel_inspector = None;
    ui.panel_canvas = None;
    ui.panel_add_popup = None;
    ui.panel_tabs.clear();

    let hits = {
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        let Some(page) = ui.panel_book.active().cloned() else {
            return;
        };
        let toolbar_y = area.y;
        let mode_label = if ui.panel_edit { "Operate" } else { "Edit" };
        // Top row: file/mode actions on the right, page tabs fill the left.
        let mut rx = area.right().saturating_sub(1);
        for (label, action, style, w) in [
            (
                "Import…",
                PanelShellAction::Import,
                btn,
                (text_width("Import…") + 2) as u16,
            ),
            (
                "Export…",
                PanelShellAction::Export,
                btn,
                (text_width("Export…") + 2) as u16,
            ),
            (
                mode_label,
                PanelShellAction::EditToggle,
                primary,
                (text_width("Operate") + 2) as u16,
            ),
        ] {
            if rx < w {
                break;
            }
            rx = rx.saturating_sub(w);
            draw_p_action_button(
                &mut hits,
                view,
                Rect::new(rx, toolbar_y, w, 1),
                label,
                style,
                action,
                true,
            );
            rx = rx.saturating_sub(1);
        }
        let tabs_end = rx;
        let mut tx = area.x + 1;
        for entry in ui.panel_book.pages.clone() {
            let label = TableState::clip_text(&entry.name, 16);
            let w = (text_width(&label) + 2).max(4);
            if tx + w > tabs_end {
                break;
            }
            let rect = Rect::new(tx, toolbar_y, w, 1);
            let active = entry.id == page.id;
            let style = if active { primary } else { btn };
            draw_p_action_button(
                &mut hits,
                view,
                rect,
                &label,
                style,
                PanelShellAction::SelectPage(entry.id.clone()),
                true,
            );
            ui.panel_tabs.push((rect, entry.id));
            tx += w + 1;
        }
        let add_page = "+ Page";
        let add_page_w = (text_width(add_page) + 2) as u16;
        if tx + add_page_w <= tabs_end {
            draw_p_action_button(
                &mut hits,
                view,
                Rect::new(tx, toolbar_y, add_page_w, 1),
                add_page,
                btn,
                PanelShellAction::PageNew,
                true,
            );
        }

        // Second row exists only in Edit mode: undo/redo and + Add.
        if ui.panel_edit {
            let page_y = toolbar_y + 1;
            let mut bx = area.x + 1;
            let mut place = |bx: &mut u16,
                             label: &str,
                             action: PanelShellAction,
                             style: Style,
                             enabled: bool| {
                let w = text_width(label) + 2;
                if *bx + w > area.right() {
                    return;
                }
                draw_p_action_button(
                    &mut hits,
                    view,
                    Rect::new(*bx, page_y, w, 1),
                    label,
                    style,
                    action,
                    enabled,
                );
                *bx += w + 1;
            };
            let can_undo = !ui.panel_undo.is_empty();
            let can_redo = !ui.panel_redo.is_empty();
            place(&mut bx, "Undo", PanelShellAction::Undo, btn, can_undo);
            place(&mut bx, "Redo", PanelShellAction::Redo, btn, can_redo);
            bx += 1;
            let label = "+ Add ▾";
            let w = (text_width(label) + 2) as u16;
            if bx + w <= area.right() {
                let rect = Rect::new(bx, page_y, w, 1);
                draw_p_action_button(
                    &mut hits,
                    view,
                    rect,
                    label,
                    accent,
                    PanelShellAction::OpenAddMenu,
                    true,
                );
                if ui.panel_add_select.is_open() {
                    let bounds = Rect::new(0, 0, view.width(), view.height());
                    let layout = ui.panel_add_select.popup_layout(
                        rect,
                        bounds,
                        WIDGET_KINDS.len() as u16,
                        canvat::PopupPlacement::Below,
                        0,
                    );
                    ui.panel_add_popup = Some(layout);
                }
            }
        }

        let has_inspector = ui.panel_edit;
        let notice_y = area.bottom().saturating_sub(1);
        let canvas_top = toolbar_y + 1 + u16::from(ui.panel_edit);
        let canvas_rect = Rect::new(
            area.x,
            canvas_top,
            area.w,
            notice_y.saturating_sub(canvas_top),
        );
        view.fill_bg(canvas_rect, p.background);
        view.outline(canvas_rect, Line::thin(p.border));
        let inner = Rect::new(
            canvas_rect.x + 1,
            canvas_rect.y + 1,
            canvas_rect.w.saturating_sub(2),
            canvas_rect.h.saturating_sub(2),
        );
        if inner.is_empty() {
            return;
        }
        // Right gutter for the inspector; the character-cell canvas keeps
        // its 1:1 page size inside the remaining area.
        let canvas_w = if has_inspector {
            let side_w = 34.min(inner.w / 3);
            inner.w.saturating_sub(side_w + 1)
        } else {
            inner.w
        };
        let canvas = Rect::new(
            inner.x,
            inner.y,
            page.width.min(canvas_w),
            page.height.min(inner.h),
        );
        ui.panel_canvas = Some(canvas);
        view.fill_bg(canvas, p.panel);
        view.outline(canvas, Line::thin(p.border_soft));
        if page.widgets.is_empty() {
            let text = if ui.panel_edit {
                " Empty page — pick a widget kind above and press Add."
            } else {
                " Empty panel page — switch to Edit to add controls."
            };
            view.print(
                canvas.x + 1,
                canvas.y + canvas.h / 2,
                &TableState::clip_text(text, canvas.w.saturating_sub(2)),
                st(p.dim),
            );
        }
        let edit = ui.panel_edit;
        let selected = ui.panel_selected.clone();
        draw_panel_widgets(
            app,
            ui,
            view,
            &page,
            canvas,
            p,
            PanelWidgetMode {
                edit,
                selected: selected.as_deref(),
                slot: None,
            },
            &mut hits,
        );

        // Edit inspector.
        if has_inspector {
            let side_x = inner.x + inner.w.saturating_sub(34.min(inner.w / 3));
            let side = Rect::new(
                side_x,
                inner.y,
                inner.w.saturating_sub(side_x.saturating_sub(inner.x)),
                inner.h,
            );
            ui.panel_inspector = Some(side);
            view.vline(
                side.x.saturating_sub(1),
                side.y,
                side.h,
                Line::thin(p.border_soft),
            );
            if let Some(widget) = page
                .widgets
                .iter()
                .find(|widget| Some(widget_str(widget, "id").to_string()) == ui.panel_selected)
            {
                view.print(
                    side.x + 1,
                    side.y,
                    &TableState::clip_text(
                        &format!(" {} inspector", widget_str(widget, "kind")),
                        side.w.saturating_sub(1),
                    ),
                    bold,
                );
                let fields = inspector_fields(app, widget, &page);
                let rows_y = side.y + 1;
                let rows_h = side.h.saturating_sub(2);
                ui.panel_scroll.set_len(fields.len());
                ui.panel_scroll.set_viewport(rows_h);
                let offset = ui.panel_scroll.offset();
                for (row, (label, control)) in
                    fields.iter().enumerate().skip(offset).take(rows_h as usize)
                {
                    let ry = rows_y + (row - offset) as u16;
                    if ry >= side.bottom().saturating_sub(1) {
                        break;
                    }
                    view.print(
                        side.x + 1,
                        ry,
                        &TableState::clip_text(label, 9),
                        st(p.muted),
                    );
                    let control_rect = Rect::new(side.x + 11, ry, side.w.saturating_sub(11), 1);
                    match control {
                        InspectorControl::Text(key) => {
                            let value = panel_input_display(ui, widget, key);
                            draw_p_field(
                                view,
                                control_rect,
                                ui,
                                key.clone(),
                                &value,
                                value.is_empty(),
                                p,
                                ticks,
                                &mut hits,
                            );
                        }
                        InspectorControl::Select(value, action) => {
                            let label = format!("{value} ▾");
                            let w = (text_width(&label) + 2).min(control_rect.w);
                            draw_p_action_button(
                                &mut hits,
                                view,
                                Rect::new(control_rect.x, ry, w, 1),
                                &label,
                                btn,
                                action.clone(),
                                true,
                            );
                        }
                    }
                }
                let action_y = side.bottom().saturating_sub(1);
                draw_p_action_button(
                    &mut hits,
                    view,
                    Rect::new(side.x + 1, action_y, 9, 1),
                    "Duplicate",
                    btn,
                    PanelShellAction::DuplicateWidget,
                    true,
                );
                draw_p_action_button(
                    &mut hits,
                    view,
                    Rect::new(side.x + 11, action_y, 6, 1),
                    "Delete",
                    danger,
                    PanelShellAction::DeleteWidget,
                    true,
                );
            } else {
                view.print(
                    side.x + 1,
                    side.y,
                    &TableState::clip_text(" Page inspector", side.w.saturating_sub(1)),
                    bold,
                );
                let rows = [
                    ("Name", PanelInput::PageName, page.name.clone()),
                    ("Width", PanelInput::PageWidth, page.width.to_string()),
                    ("Height", PanelInput::PageHeight, page.height.to_string()),
                ];
                for (row, (label, key, value)) in rows.into_iter().enumerate() {
                    let ry = side.y + 1 + row as u16;
                    if ry >= side.bottom().saturating_sub(1) {
                        break;
                    }
                    view.print(
                        side.x + 1,
                        ry,
                        &TableState::clip_text(label, 9),
                        st(p.muted),
                    );
                    let control_rect = Rect::new(side.x + 10, ry, side.w.saturating_sub(10), 1);
                    draw_p_field(
                        view,
                        control_rect,
                        ui,
                        key,
                        &value,
                        false,
                        p,
                        ticks,
                        &mut hits,
                    );
                }
                view.print(
                    side.x + 1,
                    side.bottom().saturating_sub(3),
                    &TableState::clip_text("20–400 × 5–300 chars", side.w.saturating_sub(2)),
                    st(p.dim),
                );
            }
        }

        // Footer notice. An active page-name or setpoint edit takes the row.
        let footer_edit = match ui.panel_input.as_ref() {
            Some((key @ PanelInput::SetpointValue(_), _)) => Some(("Setpoint", key.clone())),
            Some((key @ PanelInput::PageName, _)) if !ui.panel_edit => {
                Some(("Page name", key.clone()))
            }
            _ => None,
        };
        if let Some((label, key)) = footer_edit {
            let label_text = format!(" {label} ");
            let label_w = text_width(&label_text) as u16;
            view.print(area.x + 1, notice_y, &label_text, bold);
            let field = Rect::new(
                area.x + 1 + label_w,
                notice_y,
                16.min(area.w.saturating_sub(label_w + 3)),
                1,
            );
            draw_p_field(view, field, ui, key, "", false, p, ticks, &mut hits);
        } else {
            let notice = if !ui.panel_notice.is_empty() {
                format!(" {}", ui.panel_notice)
            } else if ui.panel_edit {
                if ui.panel_selected.is_some() {
                    " Right-click a control for Copy / Paste / Duplicate / Delete; drag its █ corner to resize."
                        .to_string()
                } else {
                    " Page inspector: Name / Width / Height; right-click a page tab for Duplicate / Rename / Delete."
                        .to_string()
                }
            } else {
                format!(
                    " Canvas {}×{} chars · click buttons, toggles and setpoints to operate.",
                    page.width, page.height
                )
            };
            view.print(
                area.x + 1,
                notice_y,
                &TableState::clip_text(&notice, area.w.saturating_sub(2)),
                if !ui.panel_notice.is_empty() {
                    error_style
                } else {
                    st(p.dim)
                },
            );
        }
        hits
    };
    let _ = accent;
    let _ = bold;
    ui.hits.extend(hits);
    if ui.panel_add_select.is_open()
        && let Some(layout) = ui.panel_add_popup
    {
        view.cover(layout.rect, Style::new().fg(p.text).bg(p.popup));
        ui.panel_add_select
            .render_popup(view, layout.rect, &super::theme::popup_style());
    }
}

fn palette_color(p: &Palette, slot: u16) -> canvat::Color {
    p.series[usize::from(slot) % p.series.len()]
}

fn panel_input_display(
    ui: &Ui,
    widget: &serde_json::Map<String, serde_json::Value>,
    key: &PanelInput,
) -> String {
    let _ = ui;
    match key {
        PanelInput::Label => widget_str(widget, "label").to_string(),
        PanelInput::Digits => super::app::fmt_num(widget_f64(widget, "digits", 1.0)),
        PanelInput::Min => super::app::fmt_num(widget_f64(widget, "min", 0.0)),
        PanelInput::Max => super::app::fmt_num(widget_f64(widget, "max", 100.0)),
        PanelInput::Threshold => super::app::fmt_num(widget_f64(widget, "threshold", 0.0)),
        PanelInput::Color => widget_u16(widget, "color", 1).to_string(),
        PanelInput::Step => super::app::fmt_num(widget_f64(widget, "step", 1.0)),
        PanelInput::Script => widget_str(widget, "script").to_string(),
        PanelInput::Argument => super::app::fmt_num(widget_f64(widget, "argument", 0.0)),
        PanelInput::PanelShellAction => widget_str(widget, "panelAction").to_string(),
        PanelInput::FrameBus => frame_value(widget, "bus", "0"),
        PanelInput::FrameTarget => frame_target_text(widget),
        PanelInput::FrameData => frame_value(widget, "data", ""),
        PanelInput::FrameSignals => frame_value(widget, "signals", ""),
        PanelInput::PosX => widget_u16(widget, "x", 0).to_string(),
        PanelInput::PosY => widget_u16(widget, "y", 0).to_string(),
        PanelInput::SizeW => widget_u16(widget, "w", 1).to_string(),
        PanelInput::SizeH => widget_u16(widget, "h", 1).to_string(),
        PanelInput::PageName | PanelInput::PageWidth | PanelInput::PageHeight => String::new(),
        PanelInput::SetpointValue(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_file(widgets: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "format": PANEL_FILE_FORMAT,
            "version": 1,
            "page": {"name": "Imported", "width": 80, "height": 24, "widgets": widgets}
        })
    }

    #[test]
    fn strict_import_rejects_overlap_unknown_and_out_of_bounds() {
        let good = page_file(serde_json::json!([
            {"kind":"value","label":"V","source":"sysvar:SysVar::A","digits":1,"x":2,"y":2,"w":16,"h":6}
        ]));
        let page = parse_import_page(&good, 0).expect("valid page");
        assert_eq!(page.widgets.len(), 1);
        assert_eq!(widget_id(&page.widgets[0]), "value1");
        let overlap = page_file(serde_json::json!([
            {"kind":"value","x":0,"y":0,"w":16,"h":6},
            {"kind":"lamp","x":4,"y":4,"w":10,"h":3}
        ]));
        assert!(
            parse_import_page(&overlap, 0)
                .unwrap_err()
                .contains("overlaps")
        );
        let unknown = page_file(serde_json::json!([
            {"kind":"dial","x":0,"y":0,"w":16,"h":6}
        ]));
        assert!(
            parse_import_page(&unknown, 0)
                .unwrap_err()
                .contains("unknown type")
        );
        let removed_gauge = page_file(serde_json::json!([
            {"kind":"gauge","x":0,"y":0,"w":16,"h":3}
        ]));
        assert!(
            parse_import_page(&removed_gauge, 0)
                .unwrap_err()
                .contains("unknown type")
        );
        assert!(!widget_kind_labels().contains(&"Gauge"));
        let outside = page_file(serde_json::json!([
            {"kind":"value","x":70,"y":0,"w":16,"h":6}
        ]));
        assert!(
            parse_import_page(&outside, 0)
                .unwrap_err()
                .contains("outside")
        );
    }

    #[test]
    fn export_strips_widget_ids_and_round_trips() {
        let page = PanelPage {
            id: "page1".into(),
            name: "Main".into(),
            width: 80,
            height: 24,
            widgets: vec![serde_json::json!({
                "id":"button1","kind":"button","label":"Go","action":"none","x":1,"y":2,"w":20,"h":6
            })
            .as_object()
            .unwrap()
            .clone()],
        };
        let value = export_page_value(&page);
        assert!(value["page"]["widgets"][0].get("id").is_none());
        let back = parse_import_page(&value, 0).expect("round trip");
        assert_eq!(back.widgets.len(), 1);
        assert_eq!(widget_id(&back.widgets[0]), "button1");
    }

    #[test]
    fn edit_mode_grips_page_canvas_and_bottom_right_block_resizes() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::EditToggle);
        native.execute_panel_action(PanelShellAction::AddWidgetKind("button".into()));
        let id = native.ui.panel_selected.clone().expect("selected widget");
        let mut buffer = canvat::Buffer::new(112, 40);
        {
            let mut view = buffer.view();
            crate::native::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let canvas = native.ui.panel_canvas.expect("page canvas stored");
        let widget = native
            .ui
            .panel_book
            .active()
            .expect("page")
            .widgets
            .iter()
            .find(|widget| widget_id(widget) == id)
            .cloned()
            .expect("widget");
        let rect = widget_rect(&widget, canvas);
        let handle = Rect::new(rect.right() - 1, rect.bottom() - 1, 1, 1);
        assert_eq!(
            buffer.cell(handle.x, handle.y).ch,
            '█',
            "resize handle fills the bottom-right cell with a block"
        );
        let (w0, h0) = (widget_u16(&widget, "w", 0), widget_u16(&widget, "h", 0));
        let mouse = |x: u16, y: u16, kind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: 1,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        native.handle_panel_mouse(mouse(
            handle.x,
            handle.y,
            MouseKind::Down(MouseButton::Left),
        ));
        assert!(
            native
                .ui
                .panel_drag
                .as_ref()
                .is_some_and(|drag| drag.resize),
            "pressing the bottom-right block starts a resize drag"
        );
        native.handle_panel_mouse(mouse(
            handle.x + 2,
            handle.y + 1,
            MouseKind::Drag(MouseButton::Left),
        ));
        native.handle_panel_mouse(mouse(
            handle.x + 2,
            handle.y + 1,
            MouseKind::Up(MouseButton::Left),
        ));
        assert!(native.ui.panel_drag.is_none());
        let widget = native
            .ui
            .panel_book
            .active()
            .expect("page")
            .widgets
            .iter()
            .find(|widget| widget_id(widget) == id)
            .expect("widget");
        assert_eq!(widget_u16(widget, "w", 0), w0 + 2);
        assert_eq!(widget_u16(widget, "h", 0), h0 + 1);
    }

    #[test]
    fn inspector_numeric_field_text_stays_in_place_while_editing() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::EditToggle);
        native.execute_panel_action(PanelShellAction::AddWidgetKind("button".into()));
        let render = |native: &mut NativeApp| {
            let mut buffer = canvat::Buffer::new(112, 40);
            {
                let mut view = buffer.view();
                crate::native::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            buffer
        };
        let _ = render(&mut native);
        let field_rect = |native: &NativeApp, key: &PanelInput| {
            native
                .ui
                .hits
                .iter()
                .rev()
                .find_map(|(rect, hit)| {
                    matches!(
                        hit,
                        Hit::Panel(PanelShellAction::StartInput(input)) if input == key
                    )
                    .then_some(*rect)
                })
                .expect("inspector numeric field hit")
        };
        let key = PanelInput::SizeW;
        let rect = field_rect(&native, &key);
        let buffer = render(&mut native);
        let before: String = (rect.x..rect.x + 2)
            .map(|x| buffer.cell(x, rect.y).ch)
            .collect();
        assert_eq!(
            before, "12",
            "inactive width starts at the field's left cell"
        );

        native.execute_panel_action(PanelShellAction::StartInput(key.clone()));
        let buffer = render(&mut native);
        let active_rect = field_rect(&native, &key);
        assert_eq!(active_rect.x, rect.x, "editing keeps the field anchored");
        let after: String = (rect.x..rect.x + 2)
            .map(|x| buffer.cell(x, rect.y).ch)
            .collect();
        assert_eq!(
            after, before,
            "numbers do not shift left by one cell while editing"
        );
        native.ui.panel_input = None;
    }

    #[test]
    fn edit_inspector_sets_page_size_and_rejects_clipping_controls() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::EditToggle);
        let render_text = |native: &mut NativeApp| -> String {
            let mut buffer = canvat::Buffer::new(112, 40);
            {
                let mut view = buffer.view();
                crate::native::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            let mut out = String::new();
            for y in 0..40u16 {
                for x in 0..112u16 {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        out.push(ch);
                    }
                }
                out.push('\n');
            }
            out
        };
        let set = |native: &mut NativeApp, key: PanelInput, value: &str| -> bool {
            native.execute_panel_action(PanelShellAction::StartInput(key));
            if let Some((_, input)) = native.ui.panel_input.as_mut() {
                input.set_text(value);
            }
            native.commit_panel_input()
        };

        // Edit mode always has the inspector; with no selection it exposes
        // page properties, including canvas size.
        let out = render_text(&mut native);
        assert!(native.ui.panel_inspector.is_some(), "{out}");
        assert!(out.contains("Page inspector"), "{out}");
        assert!(out.contains("Width") && out.contains("Height"), "{out}");
        assert!(set(&mut native, PanelInput::PageWidth, "100"));
        assert!(set(&mut native, PanelInput::PageHeight, "12"));
        let page = native.ui.panel_book.active().cloned().unwrap();
        assert_eq!((page.width, page.height), (100, 12));

        for (key, value) in [
            (PanelInput::PageWidth, "0"),
            (PanelInput::PageWidth, "401"),
            (PanelInput::PageHeight, "4"),
            (PanelInput::PageHeight, "301"),
            (PanelInput::PageHeight, "abc"),
        ] {
            native.execute_panel_action(PanelShellAction::StartInput(key));
            if let Some((_, input)) = native.ui.panel_input.as_mut() {
                input.set_text(value);
            }
            assert!(!native.commit_panel_input(), "{value} must be rejected");
            assert!(!native.ui.panel_notice.is_empty());
            native.ui.panel_input = None;
            native.ui.panel_notice.clear();
        }

        // A control in the bottom-right corner can be edited; clicking empty
        // canvas deselects it and brings the Page inspector back.
        native.execute_panel_action(PanelShellAction::AddWidgetKind("button".into()));
        assert!(set(&mut native, PanelInput::PosX, "68"));
        let _ = render_text(&mut native);
        let canvas = native.ui.panel_canvas.expect("canvas rect");
        let mouse = MouseEvent {
            x: canvas.x + canvas.w.saturating_sub(1),
            y: canvas.bottom().saturating_sub(1),
            x_frac: 0,
            y_frac: 0,
            kind: MouseKind::Down(MouseButton::Left),
            clicks: 1,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        native.handle_panel_mouse(mouse);
        assert!(native.ui.panel_selected.is_none());
        let out = render_text(&mut native);
        assert!(out.contains("Page inspector"), "{out}");

        // Shrinking below a control's extent is rejected with an inline notice.
        native.execute_panel_action(PanelShellAction::StartInput(PanelInput::PageWidth));
        if let Some((_, input)) = native.ui.panel_input.as_mut() {
            input.set_text("79");
        }
        assert!(!native.commit_panel_input());
        assert!(
            native.ui.panel_notice.contains("outside"),
            "{:?}",
            native.ui.panel_notice
        );
        assert_eq!(native.ui.panel_book.active().unwrap().width, 100);
        native.ui.panel_input = None;
        native.ui.panel_notice.clear();
        assert!(set(&mut native, PanelInput::PageWidth, "80"));
        native.execute_panel_action(PanelShellAction::Undo);
        assert_eq!(native.ui.panel_book.active().unwrap().width, 100);
    }

    #[test]
    fn panel_tabs_and_context_menus_cover_page_and_widget_actions() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::PageNew);
        native.execute_panel_action(PanelShellAction::PageNew);
        assert_eq!(native.ui.panel_book.pages.len(), 3);
        let render = |native: &mut NativeApp, w: u16, h: u16| {
            let mut buffer = canvat::Buffer::new(w, h);
            {
                let mut view = buffer.view();
                crate::native::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            let mut out = String::new();
            for y in 0..h {
                for x in 0..w {
                    let ch = buffer.cell(x, y).ch;
                    if ch != '\0' {
                        out.push(ch);
                    }
                }
                out.push('\n');
            }
            out
        };
        let out = render(&mut native, 112, 40);
        assert!(
            out.contains("Overview") && out.contains("Page 2") && out.contains("+ Page"),
            "{out}"
        );
        assert!(!out.contains("Prev") && !out.contains("Next"), "{out}");
        assert!(
            !out.contains("Panel  ·") && !out.contains("[EDIT]"),
            "{out}"
        );
        assert_eq!(native.ui.panel_tabs.len(), 3);

        let mouse = |x: u16, y: u16, kind| MouseEvent {
            x,
            y,
            x_frac: 0,
            y_frac: 0,
            kind,
            clicks: 1,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        let first_tab = native.ui.panel_tabs[0].0;
        let first_id = native.ui.panel_book.pages[0].id.clone();
        native.handle_panel_mouse(mouse(
            first_tab.x + 1,
            first_tab.y,
            MouseKind::Down(MouseButton::Left),
        ));
        assert_eq!(native.ui.panel_book.active_id, first_id);

        native.handle_panel_mouse(mouse(
            first_tab.x + 1,
            first_tab.y,
            MouseKind::Down(MouseButton::Right),
        ));
        let menu = native.ui.menu.as_ref().expect("page context menu opens");
        assert!(matches!(
            menu.actions.as_slice(),
            [
                Some(MenuAction::PanelShellCmd(PanelShellAction::PageDuplicate)),
                Some(MenuAction::PanelShellCmd(PanelShellAction::RenamePage)),
                Some(MenuAction::PanelShellCmd(PanelShellAction::PageDelete)),
            ]
        ));
        native.ui.close_menu();

        // Widget right-click in Edit exposes Copy / Paste / Duplicate / Delete.
        assert!(native.ui.panel_edit, "+ Page enters Edit mode");
        native.execute_panel_action(PanelShellAction::AddWidgetKind("button".into()));
        let id = native.ui.panel_selected.clone().expect("button selected");
        let _ = render(&mut native, 112, 40);
        let canvas = native.ui.panel_canvas.expect("canvas");
        let widget = native
            .ui
            .panel_book
            .active()
            .unwrap()
            .widgets
            .iter()
            .find(|widget| widget_id(widget) == id)
            .cloned()
            .unwrap();
        let rect = widget_rect(&widget, canvas);
        native.handle_panel_mouse(mouse(rect.x, rect.y, MouseKind::Down(MouseButton::Right)));
        let menu = native.ui.menu.as_ref().expect("widget context menu opens");
        assert!(matches!(
            menu.actions.as_slice(),
            [
                Some(MenuAction::PanelShellCmd(PanelShellAction::CopyWidget)),
                None,
                None,
                Some(MenuAction::PanelShellCmd(PanelShellAction::DuplicateWidget)),
                Some(MenuAction::PanelShellCmd(PanelShellAction::DeleteWidget)),
            ]
        ));
        native.ui.close_menu();
        native.execute_panel_action(PanelShellAction::CopyWidget);
        native.handle_panel_mouse(mouse(rect.x, rect.y, MouseKind::Down(MouseButton::Right)));
        let menu = native
            .ui
            .menu
            .as_ref()
            .expect("widget context menu reopens");
        assert!(matches!(
            menu.actions.get(1),
            Some(Some(MenuAction::PanelShellCmd(
                PanelShellAction::PasteWidget
            )))
        ));
        native.ui.close_menu();
    }

    #[test]
    fn panel_undo_redo_copy_paste_and_band_set_binding() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.session.band_sets.push(crate::band::BandSet {
            id: "zones".into(),
            name: "Zones".into(),
            bands: vec![
                crate::band::Band {
                    upper: Some(10.0),
                    inclusive: false,
                    text: "low".into(),
                    color: Some(0),
                },
                crate::band::Band::final_band(Some(1)),
            ],
        });
        native.execute_panel_action(PanelShellAction::EditToggle);
        native.execute_panel_action(PanelShellAction::AddWidgetKind("value".into()));
        let first = native.ui.panel_selected.clone().expect("value selected");
        native.execute_panel_action(PanelShellAction::SetBandSet("zones".into()));
        let widget = native
            .ui
            .panel_book
            .active()
            .unwrap()
            .widgets
            .iter()
            .find(|widget| widget_id(widget) == first)
            .cloned()
            .unwrap();
        assert_eq!(widget_str(&widget, "bandSet"), "zones");
        assert_eq!(band_slot_for_value(&native.session, &widget, 5.0), Some(0));
        assert_eq!(band_slot_for_value(&native.session, &widget, 50.0), Some(1));

        native.execute_panel_action(PanelShellAction::CopyWidget);
        native.execute_panel_action(PanelShellAction::PasteWidget);
        assert_eq!(native.ui.panel_book.active().unwrap().widgets.len(), 2);
        let pasted = native.ui.panel_selected.clone().unwrap();
        assert_ne!(pasted, first);
        assert_eq!(
            widget_str(
                &native.ui.panel_book.active().unwrap().widgets[1],
                "bandSet"
            ),
            "zones"
        );

        native.execute_panel_action(PanelShellAction::Undo);
        assert_eq!(native.ui.panel_book.active().unwrap().widgets.len(), 1);
        assert_eq!(native.ui.panel_selected.as_deref(), Some(first.as_str()));
        native.execute_panel_action(PanelShellAction::Redo);
        assert_eq!(native.ui.panel_book.active().unwrap().widgets.len(), 2);
        assert_eq!(native.ui.panel_selected.as_deref(), Some(pasted.as_str()));
        native.execute_panel_action(PanelShellAction::Undo);
        native.execute_panel_action(PanelShellAction::Undo);
        let widget = native.ui.panel_book.active().unwrap().widgets[0].clone();
        assert!(
            widget.get("bandSet").is_none(),
            "undo restores the property edit"
        );
    }

    #[test]
    fn panel_value_supports_ordered_multi_source_interface() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::EditToggle);
        native.execute_panel_action(PanelShellAction::AddWidgetKind("value".into()));
        let id = native.ui.panel_selected.clone().expect("value selected");
        let catalog = super::super::model::build_catalog(&native.session);
        let keys: Vec<_> = catalog
            .channels
            .iter()
            .flat_map(|channel| &channel.messages)
            .flat_map(|message| &message.signals)
            .map(|signal| signal.key.clone())
            .take(2)
            .collect();
        assert_eq!(keys.len(), 2, "sample catalog needs two signals");
        let first = keys[0].text();
        let second = keys[1].text();
        assert!(native.set_panel_widget_sources(&id, &[first.clone(), second.clone()]));
        let widget = native
            .ui
            .panel_book
            .active()
            .unwrap()
            .widgets
            .iter()
            .find(|widget| widget_id(widget) == id)
            .cloned()
            .unwrap();
        assert_eq!(widget_sources(&widget), vec![first.clone(), second.clone()]);
        assert_eq!(
            widget_str(&widget, "source"),
            first,
            "first source stays legacy source"
        );
        assert!(
            panel_source_display(&native.session, &widget).ends_with("(+1)"),
            "inspector summary shows extra source count"
        );
        for key in &keys {
            assert!(
                native.session.snap.subs.iter().any(|sub| &sub.key == key),
                "every selected source is subscribed"
            );
        }
        // Replacing sources prunes subscriptions no longer referenced by the widget.
        assert!(native.set_panel_widget_sources(&id, std::slice::from_ref(&second)));
        assert!(
            !native
                .session
                .snap
                .subs
                .iter()
                .any(|sub| sub.key == keys[0]),
            "dropped source subscription is pruned"
        );
        assert!(
            native
                .session
                .snap
                .subs
                .iter()
                .any(|sub| sub.key == keys[1])
        );
        // Clearing the ordered list clears both the legacy source and the array.
        assert!(native.set_panel_widget_sources(&id, &[]));
        let widget = native
            .ui
            .panel_book
            .active()
            .unwrap()
            .widgets
            .iter()
            .find(|widget| widget_id(widget) == id)
            .cloned()
            .unwrap();
        assert!(widget_sources(&widget).is_empty());
        assert_eq!(widget_str(&widget, "source"), "");
        assert!(
            !native
                .session
                .snap
                .subs
                .iter()
                .any(|sub| sub.key == keys[1])
        );
    }

    #[test]
    fn panel_value_and_bar_min_height_is_two_rows_and_bar_starts_with_sources() {
        assert_eq!(widget_min_size("value"), (5, 2));
        assert_eq!(widget_min_size("bar"), (5, 2));
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        native.execute_panel_action(PanelShellAction::EditToggle);
        native.execute_panel_action(PanelShellAction::AddWidgetKind("bar".into()));
        let id = native.ui.panel_selected.clone().expect("bar selected");
        let widget = native
            .ui
            .panel_book
            .active()
            .unwrap()
            .widgets
            .iter()
            .find(|widget| widget_id(widget) == id)
            .cloned()
            .unwrap();
        assert!(widget_sources(&widget).is_empty());
        assert!(
            widget
                .get("sources")
                .and_then(|value| value.as_array())
                .is_some(),
            "new Bar widgets expose the ordered sources array"
        );
        assert_eq!(widget_u16(&widget, "h", 0), 2);
    }

    #[test]
    fn panel_value_and_bar_support_multi_source_layout() {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.shell_mode = ShellMode::Panel;
        for (name, init, unit) in [("A", 11.0, "rpm"), ("B", 22.0, "km/h")] {
            native.session.send(crate::bus::BusCommand::DefineSysVar(
                crate::bus::SysVarDef {
                    namespace: "Demo".into(),
                    name: name.into(),
                    init,
                    min: Some(0.0),
                    max: Some(100.0),
                    unit: unit.into(),
                    comment: String::new(),
                    label_sets: Vec::new(),
                    band_set_id: None,
                    labels: Vec::new(),
                },
            ));
        }
        native.session.send(crate::bus::BusCommand::SetSysVar {
            namespace: "Demo".into(),
            name: "B".into(),
            value: 22.0,
        });
        native.session.refresh_snapshot();
        let page = native.ui.panel_book.active_mut().unwrap();
        page.widgets = vec![
            serde_json::json!({
                "id":"value1","kind":"value","label":"Speed",
                "sources":["sysvar:Demo::A","sysvar:Demo::B"],
                "digits":0,"x":0,"y":0,"w":26,"h":4
            })
            .as_object()
            .unwrap()
            .clone(),
            serde_json::json!({
                "id":"bar1","kind":"bar","label":"Level",
                "sources":["sysvar:Demo::A","sysvar:Demo::B"],
                "min":0,"max":100,"digits":0,"x":0,"y":5,"w":26,"h":4
            })
            .as_object()
            .unwrap()
            .clone(),
        ];
        let mut buffer = canvat::Buffer::new(112, 40);
        {
            let mut view = buffer.view();
            crate::native::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let mut out = String::new();
        for y in 0..40u16 {
            for x in 0..112u16 {
                let ch = buffer.cell(x, y).ch;
                if ch != '\0' {
                    out.push(ch);
                }
            }
            out.push('\n');
        }
        assert!(out.contains("Demo::A"), "{out}");
        assert!(out.contains("Demo::B"), "{out}");
        assert!(out.contains("rpm"), "{out}");
        assert!(out.contains("km/h"), "{out}");
        assert!(out.contains("11"), "{out}");
        assert!(out.contains("22"), "{out}");
        let canvas = native.ui.panel_canvas.expect("canvas rect");
        let first_value_row = (canvas.y..canvas.y + 2)
            .map(|y| {
                (canvas.x..canvas.x + 28)
                    .map(|x| buffer.cell(x, y).ch)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            first_value_row.contains("Demo::A") && first_value_row.contains("11"),
            "first source occupies its own two rows: {first_value_row}"
        );
        let second_value_row = (canvas.y + 2..canvas.y + 4)
            .map(|y| {
                (canvas.x..canvas.x + 28)
                    .map(|x| buffer.cell(x, y).ch)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            second_value_row.contains("Demo::B") && second_value_row.contains("22"),
            "second source starts two rows below the first: {second_value_row}"
        );
        assert!(
            buffer.vectors().len() >= 2,
            "each visible Bar source draws its own vector progress track"
        );

        native.ui.shell_mode = ShellMode::Panel;
        native.ui.panel_edit = true;
        let bar_id = "bar1".to_string();
        native.ui.panel_selected = Some(bar_id.clone());
        native.execute_panel_action(PanelShellAction::PickSource);
        assert!(
            matches!(
                native.ui.picker.as_ref().map(|picker| &picker.target),
                Some(super::super::app::PickTarget::PanelSources(id)) if id == &bar_id
            ),
            "Bar uses the two-pane multi-source picker"
        );
    }

    #[test]
    fn panel_physical_send_import_validates_signal_assignments() {
        let good = page_file(serde_json::json!([{
            "kind":"button","action":"send","x":0,"y":0,"w":12,"h":1,
            "frame":{
                "protocol":"can","bus":0,"id":256,"extended":false,
                "encoding":"physical","signals":"EngineSpeed=1200"
            }
        }]));
        assert!(parse_import_page(&good, 0).is_ok());
        let bad = page_file(serde_json::json!([{
            "kind":"button","action":"send","x":0,"y":0,"w":12,"h":1,
            "frame":{
                "protocol":"can","bus":0,"id":256,"extended":false,
                "encoding":"physical","signals":"EngineSpeed=fast"
            }
        }]));
        assert!(
            parse_import_page(&bad, 0).unwrap_err().contains("signal"),
            "invalid signal values are rejected on import"
        );
        let wrong_protocol = page_file(serde_json::json!([{
            "kind":"button","action":"send","x":0,"y":0,"w":12,"h":1,
            "frame":{
                "protocol":"eth","bus":0,"frame":"EthFrame",
                "encoding":"physical","signals":"Sig=1"
            }
        }]));
        assert!(
            parse_import_page(&wrong_protocol, 0)
                .unwrap_err()
                .contains("CAN and FlexRay")
        );
        let parsed = parse_signal_values("EngineSpeed=1200; Other=-1.5").unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed["Other"], -1.5);
    }

    fn slot_panel_test_app(
        pages: Vec<PanelPage>,
        panel_page: Option<u32>,
    ) -> (NativeApp, Option<SlotId>) {
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.ui.panel_book = PanelBook {
            active_id: pages[0].id.clone(),
            pages,
        };
        native.ui.shell_mode = ShellMode::Standard;
        native.ui.panel_edit = false;
        native.ui.panel_selected = None;
        native.ui.panel_canvas = None;
        native.ui.dock = match panel_page {
            Some(index) => super::super::app::DockLayout::single(Some(PanelRef {
                kind: super::super::app::PanelKind::PanelPage,
                id: index,
            })),
            None => super::super::app::DockLayout::single(None),
        };
        let slot = native
            .ui
            .dock
            .columns
            .iter()
            .flat_map(|column| column.slots.iter())
            .next()
            .map(|slot| slot.id);
        (native, slot)
    }

    fn panel_test_page(id: &str, name: &str, widgets: Vec<serde_json::Value>) -> PanelPage {
        PanelPage {
            id: id.into(),
            name: name.into(),
            width: 80,
            height: 24,
            widgets: widgets
                .into_iter()
                .map(|widget| widget.as_object().unwrap().clone())
                .collect(),
        }
    }

    #[test]
    fn slot_panel_draws_selected_page_read_only_at_top_left() {
        let pages = vec![
            panel_test_page(
                "page1",
                "First",
                vec![serde_json::json!({
                    "id":"button1","kind":"button","label":"Other",
                    "action":"none","x":0,"y":0,"w":12,"h":1
                })],
            ),
            panel_test_page(
                "page2",
                "Second",
                vec![serde_json::json!({
                    "id":"toggle1","kind":"toggle","label":"Lamp",
                    "sysvar":"Demo::Flag","x":2,"y":3,"w":14,"h":1
                })],
            ),
        ];
        let (mut native, slot) = slot_panel_test_app(pages, Some(1));
        let slot = slot.expect("slot");
        native.session.send(crate::bus::BusCommand::DefineSysVar(
            crate::bus::SysVarDef {
                namespace: "Demo".into(),
                name: "Flag".into(),
                init: 0.0,
                min: Some(0.0),
                max: Some(1.0),
                unit: String::new(),
                comment: String::new(),
                label_sets: Vec::new(),
                band_set_id: None,
                labels: Vec::new(),
            },
        ));
        native.session.refresh_snapshot();
        let mut buffer = canvat::Buffer::new(100, 40);
        {
            let mut view = buffer.view();
            crate::native::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let mut out = String::new();
        for y in 0..40u16 {
            for x in 0..100u16 {
                let ch = buffer.cell(x, y).ch;
                if ch != '\0' {
                    out.push(ch);
                }
            }
            out.push('\n');
        }
        assert!(out.contains("Panel · Second"), "{out}");
        assert!(out.contains("Lamp"), "{out}");
        assert!(!out.contains("Other"), "inactive page is not drawn: {out}");
        assert!(
            native.ui.hits.iter().any(|(_, hit)| matches!(
                hit,
                Hit::SlotPanelWidget { slot: hit_slot, page: 1, id }
                    if *hit_slot == slot && id == "toggle1"
            )),
            "slot widget registers an operate hit"
        );
        assert!(
            !native
                .ui
                .hits
                .iter()
                .any(|(_, hit)| matches!(hit, Hit::Panel(PanelShellAction::SelectWidget(_)))),
            "slot display registers no edit-selection hit"
        );
        assert!(native.ui.panel_canvas.is_none());
        native.press_panel_widget_on_page(Some(1), Some(slot), "toggle1");
        native.session.refresh_snapshot();
        assert_eq!(
            native
                .session
                .snap
                .sysvars
                .iter()
                .find(|view| view.def.namespace == "Demo" && view.def.name == "Flag")
                .map(|view| view.value),
            Some(1.0),
            "slot toggle operates the selected page's widget"
        );
    }

    #[test]
    fn slot_panel_setpoint_uses_slot_page_and_commits_in_standard_mode() {
        let pages = vec![
            panel_test_page("page1", "First", Vec::new()),
            panel_test_page(
                "page2",
                "Second",
                vec![serde_json::json!({
                    "id":"sp1","kind":"setpoint","label":"Target",
                    "target":"sysvar","sysvar":"Demo::Target","source":"",
                    "digits":1,"step":1,"x":1,"y":1,"w":20,"h":1,"panelAction":""
                })],
            ),
        ];
        let (mut native, slot) = slot_panel_test_app(pages, Some(1));
        let slot = slot.expect("slot");
        native.session.send(crate::bus::BusCommand::DefineSysVar(
            crate::bus::SysVarDef {
                namespace: "Demo".into(),
                name: "Target".into(),
                init: 10.0,
                min: Some(0.0),
                max: Some(100.0),
                unit: String::new(),
                comment: String::new(),
                label_sets: Vec::new(),
                band_set_id: None,
                labels: Vec::new(),
            },
        ));
        native.session.refresh_snapshot();
        native.press_panel_widget_on_page(Some(1), Some(slot), "sp1");
        assert_eq!(native.ui.panel_input_slot, Some(slot));
        assert_eq!(native.ui.panel_input_page, Some(1));
        if let Some((_, input)) = native.ui.panel_input.as_mut() {
            input.set_text("42");
        }
        assert!(native.commit_panel_input());
        native.session.refresh_snapshot();
        assert_eq!(
            native
                .session
                .snap
                .sysvars
                .iter()
                .find(|view| view.def.namespace == "Demo" && view.def.name == "Target")
                .map(|view| view.value),
            Some(42.0),
            "setpoint commits through its slot page, not the active page"
        );
        assert!(native.ui.panel_input.is_none());
        assert!(native.ui.panel_input_slot.is_none());
        assert!(native.ui.panel_input_page.is_none());
        assert!(native.session.status.contains("Value updated"));
    }

    #[test]
    fn deleting_slot_panel_page_remaps_slot_page_indexes() {
        let pages = vec![
            panel_test_page("page1", "First", Vec::new()),
            panel_test_page("page2", "Second", Vec::new()),
            panel_test_page("page3", "Third", Vec::new()),
        ];
        let (mut native, _) = slot_panel_test_app(pages, None);
        use super::super::app::{ColumnMode, DockColumn, DockLayout, DockSlot, PanelKind};
        let slot = |id| DockSlot {
            id: SlotId(id),
            panel: Some(PanelRef {
                kind: PanelKind::PanelPage,
                id: id as u32,
            }),
            weight: 18,
        };
        native.ui.dock = DockLayout {
            mode: ColumnMode::Single,
            columns: [
                DockColumn {
                    slots: vec![slot(1), slot(2)],
                },
                DockColumn::default(),
            ],
            left_width: 84,
            next_slot: 3,
        };
        native.ui.panel_book.active_id = "page2".into();
        native.execute_panel_action(PanelShellAction::PageDelete);
        assert_eq!(native.ui.panel_book.pages.len(), 2);
        let slots = &native.ui.dock.columns[0].slots;
        assert_eq!(slots[0].panel, None, "view of the deleted page is closed");
        assert_eq!(
            slots[1].panel,
            Some(PanelRef {
                kind: PanelKind::PanelPage,
                id: 1
            }),
            "later pages shift down with the page vector"
        );
    }

    #[test]
    fn widget_dimensions_are_character_cells() {
        let page = PanelPage {
            id: "page1".into(),
            name: "Cells".into(),
            width: 80,
            height: 24,
            widgets: vec![
                serde_json::json!({
                    "id": "button1",
                    "kind": "button",
                    "label": "Go",
                    "action": "none",
                    "x": 3,
                    "y": 4,
                    "w": 5,
                    "h": 1
                })
                .as_object()
                .unwrap()
                .clone(),
            ],
        };
        let value = export_page_value(&page);
        let back = parse_import_page(&value, 0).expect("5x1 character widget round-trips");
        let rect = widget_rect(&back.widgets[0], Rect::new(10, 5, 80, 24));
        assert_eq!(rect, Rect::new(13, 9, 5, 1));
    }
}
