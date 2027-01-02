//! Calibration panel and its persisted state: manual VALUE definitions,
//! A2L VALUE import, connection bar, read/write/restore actions and CCP error
//! surfaces.

use std::collections::BTreeMap;
use std::path::Path;

use canvat::{
    Key, KeyEvent, Line, Rect, Style, TableState, TextInputOptions, TextInputState, View,
    text_width, wrap_text,
};

use super::app::{CalibrationAction, CalibrationInput, Hit, MenuAction, NativeApp, PanelKey, Ui};
use super::form;
use super::theme::{self, Palette, st};
use crate::app::App as Session;
use crate::bus::BusCommand;
use crate::ccp::{
    ByteOrder, CalibrationConfig, CalibrationValueDef, CalibrationValueType, CalibrationView,
    format_number,
};

pub(super) const CALIBRATION_FORMAT_KEY: &str = "nativeCalibration";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DefField {
    Name,
    Address,
    Factor,
    Offset,
    Unit,
    Min,
    Max,
}

impl DefField {
    fn label(self) -> &'static str {
        match self {
            Self::Name => "名称",
            Self::Address => "地址",
            Self::Factor => "系数",
            Self::Offset => "偏移",
            Self::Unit => "单位",
            Self::Min => "最小",
            Self::Max => "最大",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CalibrationDefDraft {
    pub id: Option<u32>,
    pub name: String,
    pub address: String,
    pub value_type: CalibrationValueType,
    pub endian: ByteOrder,
    pub factor: String,
    pub offset: String,
    pub unit: String,
    pub min: String,
    pub max: String,
    pub read_only: bool,
}

impl CalibrationDefDraft {
    pub fn new(id: u32) -> Self {
        Self {
            id: None,
            name: format!("数值 {id}"),
            address: "0x00000000".to_string(),
            value_type: CalibrationValueType::U16,
            endian: ByteOrder::Big,
            factor: "1".to_string(),
            offset: "0".to_string(),
            unit: String::new(),
            min: String::new(),
            max: String::new(),
            read_only: false,
        }
    }

    pub fn from_def(def: &CalibrationValueDef) -> Self {
        Self {
            id: Some(def.id),
            name: def.name.clone(),
            address: format!("0x{:08X}", def.address),
            value_type: def.value_type,
            endian: def.endian,
            factor: format_number(def.factor),
            offset: format_number(def.offset),
            unit: def.unit.clone(),
            min: def.min.map(format_number).unwrap_or_default(),
            max: def.max.map(format_number).unwrap_or_default(),
            read_only: def.read_only,
        }
    }

    pub fn field(&self, field: DefField) -> &str {
        match field {
            DefField::Name => &self.name,
            DefField::Address => &self.address,
            DefField::Factor => &self.factor,
            DefField::Offset => &self.offset,
            DefField::Unit => &self.unit,
            DefField::Min => &self.min,
            DefField::Max => &self.max,
        }
    }

    pub fn set_field(&mut self, field: DefField, value: String) {
        match field {
            DefField::Name => self.name = value,
            DefField::Address => self.address = value,
            DefField::Factor => self.factor = value,
            DefField::Offset => self.offset = value,
            DefField::Unit => self.unit = value,
            DefField::Min => self.min = value,
            DefField::Max => self.max = value,
        }
    }

    pub fn validate_field(
        field: DefField,
        text: &str,
        current: &mut Self,
    ) -> Result<String, String> {
        let trimmed = text.trim();
        let normalized = match field {
            DefField::Name => {
                if trimmed.is_empty() {
                    return Err("数值名称不能为空".to_string());
                }
                trimmed.to_string()
            }
            DefField::Unit => trimmed.to_string(),
            DefField::Address => {
                let address = parse_u32_text(trimmed)
                    .ok_or_else(|| "地址必须是十六进制或十进制数字".to_string())?;
                format!("0x{address:08X}")
            }
            DefField::Factor => {
                let value = parse_f64_text(trimmed).ok_or_else(|| "系数必须是数字".to_string())?;
                if value == 0.0 {
                    return Err("系数不能为零".to_string());
                }
                format_number(value)
            }
            DefField::Offset => {
                let value = parse_f64_text(trimmed).ok_or_else(|| "偏移必须是数字".to_string())?;
                format_number(value)
            }
            DefField::Min | DefField::Max => {
                if trimmed.is_empty() {
                    String::new()
                } else {
                    let value = parse_f64_text(trimmed)
                        .ok_or_else(|| format!("{}必须是数字或留空", field.label()))?;
                    format_number(value)
                }
            }
        };
        let _ = current;
        Ok(normalized)
    }

    pub fn to_def(&self, id: u32) -> Result<CalibrationValueDef, String> {
        let address = parse_u32_text(self.address.trim())
            .ok_or_else(|| "地址必须是十六进制或十进制数字".to_string())?;
        let factor =
            parse_f64_text(self.factor.trim()).ok_or_else(|| "系数必须是数字".to_string())?;
        let offset =
            parse_f64_text(self.offset.trim()).ok_or_else(|| "偏移必须是数字".to_string())?;
        let parse_opt = |text: &str, label: &str| -> Result<Option<f64>, String> {
            let text = text.trim();
            if text.is_empty() {
                Ok(None)
            } else {
                let value =
                    parse_f64_text(text).ok_or_else(|| format!("{label}必须是数字或留空"))?;
                Ok(Some(value))
            }
        };
        let min = parse_opt(&self.min, "最小值")?;
        let max = parse_opt(&self.max, "最大值")?;
        let def = CalibrationValueDef {
            id,
            name: self.name.trim().to_string(),
            address,
            value_type: self.value_type,
            endian: self.endian,
            factor,
            offset,
            unit: self.unit.trim().to_string(),
            min,
            max,
            read_only: self.read_only,
        };
        def.validate()?;
        Ok(def)
    }
}

pub(super) fn parse_u32_text(text: &str) -> Option<u32> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        text.parse::<u32>().ok()
    }
}

pub(super) fn parse_f64_text(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let value = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok().map(|value| value as f64)
    } else {
        text.parse::<f64>().ok()
    }?;
    value.is_finite().then_some(value)
}

#[derive(Clone, PartialEq, Eq)]
struct SyncedSnapshot {
    id: u32,
    raw: Option<Vec<u8>>,
    baseline: Option<Vec<u8>>,
}

#[derive(Default)]
pub(super) struct CalibrationUi {
    pub(super) selected: Option<u32>,
    pub(super) input: Option<(CalibrationInput, TextInputState)>,
    pub(super) form: Option<CalibrationDefDraft>,
    pub(super) error: String,
    pub(super) notice: String,
    pub(super) raw_text: String,
    pub(super) phys_text: String,
    synced: Option<SyncedSnapshot>,
    last_operation_rev: u64,
}

impl CalibrationUi {
    pub(super) fn reset_for_project(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CalibrationStateFile {
    config: CalibrationConfig,
    baselines: BTreeMap<u32, Vec<u8>>,
    current: BTreeMap<u32, Vec<u8>>,
    selected: Option<u32>,
}

pub(super) fn load_calibration_state(session: &mut Session, ui: &mut Ui) {
    ui.calibration.reset_for_project();
    let saved = session
        .project_workspace
        .as_ref()
        .and_then(|workspace| workspace.get(CALIBRATION_FORMAT_KEY))
        .cloned()
        .and_then(|value| serde_json::from_value::<CalibrationStateFile>(value).ok())
        .unwrap_or_default();
    let CalibrationStateFile {
        config,
        baselines,
        current,
        selected,
    } = saved;
    ui.calibration.selected = selected.filter(|id| config.values.iter().any(|def| def.id == *id));
    if ui.calibration.selected.is_none() {
        ui.calibration.selected = config.values.first().map(|def| def.id);
    }
    session.send(BusCommand::CalibrationSetConfig {
        config,
        baselines,
        current,
    });
    session.settle();
    if !session.snap.calibration.error.is_empty()
        && session.snap.calibration.config_error.is_empty()
    {
        ui.calibration.error = session.snap.calibration.error.clone();
    }
}

pub(super) fn save_calibration_state(session: &mut Session, ui: &Ui) {
    let view = &session.snap.calibration;
    let baselines: BTreeMap<u32, Vec<u8>> = view
        .values
        .iter()
        .filter_map(|value| value.baseline.clone().map(|bytes| (value.def.id, bytes)))
        .collect();
    let current: BTreeMap<u32, Vec<u8>> = view
        .values
        .iter()
        .filter_map(|value| value.raw.clone().map(|bytes| (value.def.id, bytes)))
        .collect();
    let state = CalibrationStateFile {
        config: view.config.clone(),
        baselines,
        current,
        selected: ui.calibration.selected,
    };
    let mut workspace = session
        .project_workspace
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(object) = workspace.as_object_mut() else {
        return;
    };
    if state.config == CalibrationConfig::default()
        && state.baselines.is_empty()
        && state.current.is_empty()
        && state.selected.is_none()
    {
        object.remove(CALIBRATION_FORMAT_KEY);
    } else if let Ok(value) = serde_json::to_value(&state) {
        object.insert(CALIBRATION_FORMAT_KEY.to_string(), value);
    }
    session.project_workspace = Some(workspace);
}

fn sync_calibration_ui(ui: &mut Ui, view: &CalibrationView) {
    let cal = &mut ui.calibration;
    if cal.last_operation_rev != view.operation_rev {
        cal.last_operation_rev = view.operation_rev;
        cal.notice = view.operation_result.clone();
    }
    let valid_selected = cal
        .selected
        .filter(|id| view.config.values.iter().any(|def| def.id == *id));
    if cal.form.is_none() && valid_selected.is_none() {
        cal.selected = view.config.values.first().map(|def| def.id);
    } else {
        cal.selected = valid_selected;
    }
    let Some(id) = cal.selected else {
        cal.raw_text.clear();
        cal.phys_text.clear();
        cal.synced = None;
        return;
    };
    let Some(item) = view.values.iter().find(|value| value.def.id == id) else {
        cal.raw_text.clear();
        cal.phys_text.clear();
        cal.synced = None;
        return;
    };
    let active_raw = matches!(
        cal.input.as_ref().map(|(kind, _)| *kind),
        Some(CalibrationInput::Raw)
    );
    let active_phys = matches!(
        cal.input.as_ref().map(|(kind, _)| *kind),
        Some(CalibrationInput::Phys)
    );
    let key = SyncedSnapshot {
        id,
        raw: item.raw.clone(),
        baseline: item.baseline.clone(),
    };
    if cal.synced.as_ref() != Some(&key) {
        if !active_raw {
            cal.raw_text = item.raw_text.clone().unwrap_or_default();
        }
        if !active_phys {
            cal.phys_text = item.physical.map(format_number).unwrap_or_default();
        }
        cal.synced = Some(key);
    }
}

impl NativeApp {
    fn calibration_config(&self) -> CalibrationConfig {
        self.session.snap.calibration.config.clone()
    }

    fn next_value_id(&self) -> u32 {
        self.session
            .snap
            .calibration
            .config
            .values
            .iter()
            .map(|def| def.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    fn send_calibration_config(&mut self, config: CalibrationConfig) -> bool {
        if let Err(error) = config.validate() {
            self.ui.calibration.error = error;
            return false;
        }
        let view = &self.session.snap.calibration;
        let baselines: BTreeMap<u32, Vec<u8>> = view
            .values
            .iter()
            .filter_map(|value| value.baseline.clone().map(|bytes| (value.def.id, bytes)))
            .collect();
        let current: BTreeMap<u32, Vec<u8>> = view
            .values
            .iter()
            .filter_map(|value| value.raw.clone().map(|bytes| (value.def.id, bytes)))
            .collect();
        self.session.send(BusCommand::CalibrationSetConfig {
            config,
            baselines,
            current,
        });
        self.session.settle();
        self.ui.calibration.error.clear();
        true
    }

    fn calibration_input_failed(
        &mut self,
        kind: CalibrationInput,
        text: String,
        error: &str,
    ) -> bool {
        self.ui.calibration.error = error.to_string();
        self.ui.calibration.input = Some((kind, TextInputState::with_text(text)));
        false
    }

    pub(super) fn handle_calibration_key(&mut self, ev: KeyEvent) -> bool {
        if self.ui.calibration.input.is_none() {
            return false;
        }
        match ev.key {
            Key::Esc => {
                self.ui.calibration.input = None;
                self.ui.calibration.error.clear();
            }
            Key::Enter | Key::Tab => {
                self.commit_calibration_input();
            }
            _ => {
                let ticks = self.ui.ticks;
                if let Some((_, input)) = self.ui.calibration.input.as_mut() {
                    input.handle_key(ev, ticks);
                }
            }
        }
        true
    }

    /// Commit the focused calibration field. On validation failure the field
    /// stays active and the error is shown next to the panel controls.
    pub(super) fn commit_calibration_input(&mut self) -> bool {
        let Some((kind, input)) = self.ui.calibration.input.take() else {
            return true;
        };
        let text = input.text().to_string();
        let result: Result<(), String> = match kind {
            CalibrationInput::Cro | CalibrationInput::Dto => {
                let Some(id) = parse_u32_text(&text) else {
                    return self.calibration_input_failed(
                        kind,
                        text,
                        "CAN id 必须是十六进制或十进制数字",
                    );
                };
                let mut config = self.calibration_config();
                if kind == CalibrationInput::Cro {
                    config.cro_id = id;
                } else {
                    config.dto_id = id;
                }
                if config.cro_id > 0x1fff_ffff || config.dto_id > 0x1fff_ffff {
                    Err("CCP CAN id 最大为 0x1FFFFFFF".to_string())
                } else if config.cro_id == config.dto_id {
                    Err("CRO 和 DTO id 不能相同".to_string())
                } else if self.send_calibration_config(config) {
                    Ok(())
                } else {
                    Err(self.ui.calibration.error.clone())
                }
            }
            CalibrationInput::Station => {
                let Some(station) = parse_u32_text(&text)
                    .filter(|value| *value <= u32::from(u16::MAX))
                    .map(|value| value as u16)
                else {
                    return self.calibration_input_failed(
                        kind,
                        text,
                        "站地址必须在 0..65535 范围内",
                    );
                };
                let mut config = self.calibration_config();
                config.station_address = station;
                if self.send_calibration_config(config) {
                    Ok(())
                } else {
                    Err(self.ui.calibration.error.clone())
                }
            }
            CalibrationInput::Raw => match parse_f64_text(&text) {
                Some(_) => {
                    self.ui.calibration.raw_text = text.trim().to_string();
                    Ok(())
                }
                None => Err("原始值必须是有限数字".to_string()),
            },
            CalibrationInput::Phys => match parse_f64_text(&text) {
                Some(_) => {
                    self.ui.calibration.phys_text = text.trim().to_string();
                    Ok(())
                }
                None => Err("物理值必须是有限数字".to_string()),
            },
            CalibrationInput::Def(field) => {
                if let Some(form) = self.ui.calibration.form.as_mut() {
                    match CalibrationDefDraft::validate_field(field, &text, form) {
                        Ok(normalized) => {
                            form.set_field(field, normalized);
                            Ok(())
                        }
                        Err(error) => Err(error),
                    }
                } else {
                    Err("当前未编辑 VALUE 定义".to_string())
                }
            }
        };
        match result {
            Ok(()) => {
                self.ui.calibration.error.clear();
                self.ui.calibration.notice.clear();
                true
            }
            Err(error) => {
                self.ui.calibration.error = error;
                self.ui.calibration.input = Some((kind, TextInputState::with_text(text)));
                false
            }
        }
    }

    pub(super) fn execute_calibration_action(&mut self, action: CalibrationAction) {
        match action {
            CalibrationAction::StartInput(kind) => {
                if !self.commit_calibration_input() {
                    return;
                }
                let view = &self.session.snap.calibration;
                let initial = match kind {
                    CalibrationInput::Cro => format!("0x{:X}", view.config.cro_id),
                    CalibrationInput::Dto => format!("0x{:X}", view.config.dto_id),
                    CalibrationInput::Station => view.config.station_address.to_string(),
                    CalibrationInput::Raw => self.ui.calibration.raw_text.clone(),
                    CalibrationInput::Phys => self.ui.calibration.phys_text.clone(),
                    CalibrationInput::Def(field) => self
                        .ui
                        .calibration
                        .form
                        .as_ref()
                        .map(|form| form.field(field).to_string())
                        .unwrap_or_default(),
                };
                self.ui.calibration.input = Some((kind, TextInputState::with_text(initial)));
                self.ui.calibration.error.clear();
                self.ui.active_input = None;
                self.position_started_text_input();
            }
            CalibrationAction::BusMenu => {
                if !self.commit_calibration_input() {
                    return;
                }
                let config = self.calibration_config();
                let channels = self.session.snap.channels.clone();
                if channels.is_empty() {
                    self.ui.calibration.error = "请先在“设置 → 总线”中添加 CAN 总线".to_string();
                    return;
                }
                let options = channels
                    .iter()
                    .enumerate()
                    .map(|(index, channel)| {
                        (
                            format!("{} ▾", channel.name),
                            index == usize::from(config.bus),
                            CalibrationAction::SetBus(index as u8),
                        )
                    })
                    .collect();
                self.open_calibration_dropdown(options);
            }
            CalibrationAction::SetBus(bus) => {
                let mut config = self.calibration_config();
                config.bus = bus;
                if self.send_calibration_config(config) {
                    self.ui.calibration.notice = format!("CAN 总线已设为 {}", bus + 1);
                }
            }
            CalibrationAction::Connect => {
                if !self.commit_calibration_input() {
                    return;
                }
                let config = self.calibration_config();
                if let Err(error) = config.validate() {
                    self.ui.calibration.error = error;
                    return;
                }
                self.session.send(BusCommand::CalibrationConnect);
                self.session.settle();
                self.ui.calibration.error = self.session.snap.calibration.error.clone();
                if self.ui.calibration.error.is_empty() {
                    self.ui.calibration.notice = "正在连接…".to_string();
                }
            }
            CalibrationAction::Disconnect => {
                self.ui.calibration.input = None;
                self.session.send(BusCommand::CalibrationDisconnect);
                self.session.settle();
                self.ui.calibration.error.clear();
                self.ui.calibration.notice = "已断开连接".to_string();
            }
            CalibrationAction::ReadAll => {
                if !self.commit_calibration_input() {
                    return;
                }
                self.session.send(BusCommand::CalibrationReadAll);
                self.session.settle();
                self.ui.calibration.error = self.session.snap.calibration.error.clone();
                if self.ui.calibration.error.is_empty() {
                    self.ui.calibration.notice = "正在读取全部数值…".to_string();
                }
            }
            CalibrationAction::RestoreAll => {
                if !self.commit_calibration_input() {
                    return;
                }
                self.session
                    .send(BusCommand::CalibrationRestore { ids: Vec::new() });
                self.session.settle();
                self.ui.calibration.error = self.session.snap.calibration.error.clone();
                if self.ui.calibration.error.is_empty() {
                    self.ui.calibration.notice = "正在恢复已保存的基线…".to_string();
                }
            }
            CalibrationAction::Select(id) => {
                self.ui.calibration.input = None;
                self.ui.calibration.form = None;
                self.ui.calibration.selected = Some(id);
                self.ui.calibration.error.clear();
                self.ui.calibration.notice.clear();
                self.ui.calibration.synced = None;
            }
            CalibrationAction::StartAdd => {
                if !self.commit_calibration_input() {
                    return;
                }
                let next = self.next_value_id();
                self.ui.calibration.form = Some(CalibrationDefDraft::new(next));
                self.ui.calibration.selected = None;
                self.ui.calibration.input = None;
                self.ui.calibration.error.clear();
                self.ui.calibration.notice.clear();
            }
            CalibrationAction::StartEdit => {
                if !self.commit_calibration_input() {
                    return;
                }
                let Some(id) = self.ui.calibration.selected else {
                    self.ui.calibration.error = "请选择要编辑的 VALUE".to_string();
                    return;
                };
                let Some(def) = self
                    .session
                    .snap
                    .calibration
                    .config
                    .values
                    .iter()
                    .find(|def| def.id == id)
                else {
                    self.ui.calibration.error = "选中的 VALUE 已不存在".to_string();
                    return;
                };
                self.ui.calibration.form = Some(CalibrationDefDraft::from_def(def));
                self.ui.calibration.input = None;
                self.ui.calibration.error.clear();
                self.ui.calibration.notice.clear();
            }
            CalibrationAction::Delete => {
                if !self.commit_calibration_input() {
                    return;
                }
                let Some(id) = self.ui.calibration.selected else {
                    self.ui.calibration.error = "请选择要删除的 VALUE".to_string();
                    return;
                };
                let mut config = self.calibration_config();
                let before = config.values.len();
                config.values.retain(|def| def.id != id);
                if config.values.len() == before {
                    self.ui.calibration.error = "选中的 VALUE 已不存在".to_string();
                    return;
                }
                if self.send_calibration_config(config) {
                    self.ui.calibration.selected = None;
                    self.ui.calibration.form = None;
                    self.ui.calibration.synced = None;
                    self.ui.calibration.error.clear();
                    self.ui.calibration.notice = "已删除 VALUE".to_string();
                }
            }
            CalibrationAction::SaveDef => {
                if !self.commit_calibration_input() {
                    return;
                }
                let Some(draft) = self.ui.calibration.form.clone() else {
                    return;
                };
                let id = draft.id.unwrap_or_else(|| self.next_value_id());
                let def = match draft.to_def(id) {
                    Ok(def) => def,
                    Err(error) => {
                        self.ui.calibration.error = error;
                        return;
                    }
                };
                let mut config = self.calibration_config();
                if let Some(existing) = config.values.iter_mut().find(|entry| entry.id == id) {
                    *existing = def;
                } else {
                    config.values.push(def);
                }
                if let Err(error) = config.validate() {
                    self.ui.calibration.error = error;
                    return;
                }
                if self.send_calibration_config(config) {
                    self.ui.calibration.selected = Some(id);
                    self.ui.calibration.form = None;
                    self.ui.calibration.synced = None;
                    self.ui.calibration.error.clear();
                    self.ui.calibration.notice = "已保存 VALUE".to_string();
                }
            }
            CalibrationAction::CancelDef => {
                self.ui.calibration.form = None;
                self.ui.calibration.input = None;
                self.ui.calibration.error.clear();
            }
            CalibrationAction::ToggleReadOnly => {
                if let Some(form) = self.ui.calibration.form.as_mut() {
                    form.read_only = !form.read_only;
                }
            }
            CalibrationAction::DefTypeMenu => {
                if !self.commit_calibration_input() {
                    return;
                }
                let Some(form) = self.ui.calibration.form.as_ref() else {
                    return;
                };
                let options = CalibrationValueType::ALL
                    .into_iter()
                    .map(|kind| {
                        (
                            kind.label().to_string(),
                            kind == form.value_type,
                            CalibrationAction::SetDefType(kind),
                        )
                    })
                    .collect();
                self.open_calibration_dropdown(options);
            }
            CalibrationAction::SetDefType(value_type) => {
                if let Some(form) = self.ui.calibration.form.as_mut() {
                    form.value_type = value_type;
                }
            }
            CalibrationAction::EndianMenu => {
                if !self.commit_calibration_input() {
                    return;
                }
                let Some(form) = self.ui.calibration.form.as_ref() else {
                    return;
                };
                let options = ByteOrder::ALL
                    .into_iter()
                    .map(|order| {
                        (
                            order.label().to_string(),
                            order == form.endian,
                            CalibrationAction::SetEndian(order),
                        )
                    })
                    .collect();
                self.open_calibration_dropdown(options);
            }
            CalibrationAction::SetEndian(endian) => {
                if let Some(form) = self.ui.calibration.form.as_mut() {
                    form.endian = endian;
                }
            }
            CalibrationAction::Read(id) => {
                if !self.commit_calibration_input() {
                    return;
                }
                self.session.send(BusCommand::CalibrationRead { id });
                self.session.settle();
                self.ui.calibration.error = self.session.snap.calibration.error.clone();
                if self.ui.calibration.error.is_empty() {
                    self.ui.calibration.notice = "正在读取…".to_string();
                }
            }
            CalibrationAction::WriteRaw(id) => {
                if !self.commit_calibration_input() {
                    return;
                }
                let Some(raw) = parse_f64_text(&self.ui.calibration.raw_text) else {
                    self.ui.calibration.error = "原始值必须是有限数字".to_string();
                    return;
                };
                self.session.send(BusCommand::CalibrationWrite {
                    id,
                    raw: Some(raw),
                    physical: None,
                });
                self.session.settle();
                self.ui.calibration.error = self.session.snap.calibration.error.clone();
                if self.ui.calibration.error.is_empty() {
                    self.ui.calibration.notice = "正在写入原始值…".to_string();
                }
            }
            CalibrationAction::WritePhysical(id) => {
                if !self.commit_calibration_input() {
                    return;
                }
                let Some(physical) = parse_f64_text(&self.ui.calibration.phys_text) else {
                    self.ui.calibration.error = "物理值必须是有限数字".to_string();
                    return;
                };
                let Some(item) = self
                    .session
                    .snap
                    .calibration
                    .values
                    .iter()
                    .find(|value| value.def.id == id)
                else {
                    self.ui.calibration.error = "选中的 VALUE 已不存在".to_string();
                    return;
                };
                if item.def.read_only {
                    self.ui.calibration.error = format!("{} 为只读", item.def.name);
                    return;
                }
                if let Err(error) = item.def.raw_from_physical(physical) {
                    self.ui.calibration.error = error;
                    return;
                }
                self.session.send(BusCommand::CalibrationWrite {
                    id,
                    raw: None,
                    physical: Some(physical),
                });
                self.session.settle();
                self.ui.calibration.error = self.session.snap.calibration.error.clone();
                if self.ui.calibration.error.is_empty() {
                    self.ui.calibration.notice = "正在写入物理值…".to_string();
                }
            }
            CalibrationAction::Restore(id) => {
                if !self.commit_calibration_input() {
                    return;
                }
                self.session
                    .send(BusCommand::CalibrationRestore { ids: vec![id] });
                self.session.settle();
                self.ui.calibration.error = self.session.snap.calibration.error.clone();
                if self.ui.calibration.error.is_empty() {
                    self.ui.calibration.notice = "正在恢复基线…".to_string();
                }
            }
            CalibrationAction::LoadA2l => {
                if !self.commit_calibration_input() {
                    return;
                }
                if let Some(error) = self.a2l_import_block_reason() {
                    self.ui.calibration.error = error;
                    return;
                }
                let Some(path) = NativeApp::pick_open_path_owner(
                    self.ui.window_handle,
                    "加载 A2L",
                    vec![("A2L (*.a2l)", "*.a2l")],
                ) else {
                    return;
                };
                self.import_a2l_path(&path);
            }
        }
    }

    fn a2l_import_block_reason(&self) -> Option<String> {
        if self.ui.calibration.form.is_some() {
            return Some("加载 A2L 前请先保存或取消 VALUE 表单".to_string());
        }
        let view = &self.session.snap.calibration;
        if view.connected || view.connecting {
            return Some("加载 A2L 文件前请先断开连接".to_string());
        }
        None
    }

    /// Imports scalar VALUE definitions from an A2L file. The existing
    /// configuration is replaced atomically only after the whole file parses
    /// and validates; unsupported characteristics are summarized in the
    /// notice line instead of failing the supported ones.
    pub(super) fn import_a2l_path(&mut self, path: &Path) -> bool {
        if !self.commit_calibration_input() {
            return false;
        }
        if let Some(error) = self.a2l_import_block_reason() {
            self.ui.calibration.error = error;
            return false;
        }
        let imported = match crate::a2l::parse_a2l_file(path) {
            Ok(imported) => imported,
            Err(error) => {
                self.ui.calibration.error = error;
                return false;
            }
        };
        if imported.values.is_empty() {
            let detail = imported
                .skipped_summary()
                .map(|summary| format!(" ({summary})"))
                .unwrap_or_default();
            self.ui.calibration.error = format!("A2L 中没有受支持的 VALUE 定义{detail}");
            return false;
        }
        let skipped_count = imported.skipped.len();
        let skipped_summary = imported.skipped_summary();
        let mut config = self.calibration_config();
        config.values = imported.values;
        for (index, def) in config.values.iter_mut().enumerate() {
            def.id = index as u32 + 1;
        }
        if let Err(error) = config.validate() {
            self.ui.calibration.error = format!("A2L 导入被拒绝：{error}");
            return false;
        }
        let value_count = config.values.len();
        self.session.send(BusCommand::CalibrationSetConfig {
            config,
            baselines: BTreeMap::new(),
            current: BTreeMap::new(),
        });
        self.session.settle();
        let view = &self.session.snap.calibration;
        if !view.error.is_empty() || !view.config_error.is_empty() {
            self.ui.calibration.error = if view.config_error.is_empty() {
                view.error.clone()
            } else {
                view.config_error.clone()
            };
            return false;
        }
        self.ui.calibration.selected = view.config.values.first().map(|def| def.id);
        self.ui.calibration.form = None;
        self.ui.calibration.input = None;
        self.ui.calibration.synced = None;
        self.ui.calibration.raw_text.clear();
        self.ui.calibration.phys_text.clear();
        self.ui.calibration.error.clear();
        let file_label = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("A2L");
        let mut notice = format!("已从 {file_label} 导入 {value_count} 个 VALUE 定义");
        if let Some(summary) = skipped_summary {
            notice.push_str(&format!(" · 跳过 {skipped_count} 个：{summary}"));
        }
        self.ui.calibration.notice = notice;
        true
    }

    fn open_calibration_dropdown(&mut self, options: Vec<(String, bool, CalibrationAction)>) {
        let mut items = Vec::with_capacity(options.len());
        let mut actions = Vec::with_capacity(options.len());
        for (label, selected, action) in options {
            items.push(canvat::MenuItem::action(format!(
                "{}{label}",
                if selected { "● " } else { "  " }
            )));
            actions.push(Some(MenuAction::Calibration(action)));
        }
        let anchor = self.ui.last_hit_rect.unwrap_or(Rect::new(1, 1, 1, 1));
        let width = self.ui.view_width;
        let height = self.ui.view_height;
        self.open_menu_at_size(width, height, anchor, items, actions);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_button(
    ui: &mut Ui,
    view: &mut View<'_>,
    rect: Rect,
    label: &str,
    style: Style,
    action: CalibrationAction,
    enabled: bool,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    theme::render_button(view, rect, label, style, enabled);
    if enabled {
        ui.hits.push((rect, Hit::Calibration(action)));
    }
    let _ = p;
}

#[allow(clippy::too_many_arguments)]
fn auto_button(
    ui: &mut Ui,
    view: &mut View<'_>,
    x: &mut u16,
    right: u16,
    y: u16,
    label: &str,
    style: Style,
    action: CalibrationAction,
    enabled: bool,
    p: &Palette,
) {
    let width = text_width(label) as u16 + 2;
    if *x + width > right {
        return;
    }
    draw_button(
        ui,
        view,
        Rect::new(*x, y, width, 1),
        label,
        style,
        action,
        enabled,
        p,
    );
    *x += width + 1;
}

#[allow(clippy::too_many_arguments)]
fn draw_labeled_field(
    ui: &mut Ui,
    view: &mut View<'_>,
    x: &mut u16,
    y: u16,
    right: u16,
    label: &str,
    value: &str,
    kind: CalibrationInput,
    width: u16,
    p: &Palette,
    ticks: u64,
) {
    let label_w = text_width(label) as u16;
    if *x + label_w + 1 + width > right {
        return;
    }
    view.print(*x, y, label, st(p.muted));
    *x += label_w + 1;
    draw_field(ui, view, Rect::new(*x, y, width, 1), value, kind, p, ticks);
    *x += width + 2;
}

fn draw_field(
    ui: &mut Ui,
    view: &mut View<'_>,
    rect: Rect,
    text: &str,
    kind: CalibrationInput,
    p: &Palette,
    ticks: u64,
) {
    if rect.is_empty() {
        return;
    }
    let active = ui
        .calibration
        .input
        .as_ref()
        .is_some_and(|(active_kind, _)| *active_kind == kind);
    view.fill_bg(rect, p.input);
    if active && let Some((_, input)) = ui.calibration.input.as_mut() {
        let options = TextInputOptions::default()
            .styles(
                Style::new().fg(p.text),
                Style::new().fg(p.strong).bg(p.accent_bg),
                Style::new().fg(p.dim),
                Style::new().fg(p.background).bg(p.accent),
            )
            .background(Style::new().fg(p.text).bg(p.input));
        // Match the one-cell left padding of the inactive text so the
        // displayed and editing values start in the same column.
        let inner = Rect::new(
            rect.x.saturating_add(1),
            rect.y,
            rect.w.saturating_sub(1),
            1,
        );
        input.render(view, inner, ticks, &options);
    } else {
        view.print(
            rect.x,
            rect.y,
            &TableState::clip_text(&format!(" {text}"), rect.w),
            Style::new().fg(p.text).bg(p.input),
        );
    }
    // Draw the field boundary as rules so the input area reads as editable
    // without stealing cell columns from the text.
    view.outline(rect, Line::thin(if active { p.accent } else { p.border }));
    ui.hits
        .push((rect, Hit::Calibration(CalibrationAction::StartInput(kind))));
}

fn draw_value_list(
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    rect: Rect,
    view_model: &CalibrationView,
    selected: Option<u32>,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    let values = &view_model.values;
    if values.is_empty() {
        let x = rect.x.saturating_add(1);
        let w = rect.w.saturating_sub(2);
        view.print(
            x,
            rect.y,
            &TableState::clip_text("无 VALUE 定义", w),
            st(p.muted),
        );
        if rect.h > 1 {
            view.print(
                x,
                rect.y + 1,
                &TableState::clip_text("点击页眉中的 新 VALUE 创建", w),
                st(p.dim),
            );
        }
        return;
    }
    let scroll = ui.scrolls.entry(key).or_default();
    scroll.set_len(values.len());
    scroll.set_viewport(rect.h);
    let visible = scroll.visible_range();
    let scrollable = scroll.can_scroll();
    let text_left = rect.x.saturating_add(1);
    let text_right = rect.right().saturating_sub(if scrollable { 2 } else { 1 });
    for (row, index) in visible.enumerate() {
        let item = &values[index];
        let row_rect = Rect::new(rect.x, rect.y + row as u16, rect.w, 1);
        let is_selected = selected == Some(item.def.id);
        if is_selected {
            view.fill_bg(row_rect, p.selection_row);
        }
        let marker = if item.modified { "*" } else { " " };
        let value_text = item
            .physical
            .map(|value| {
                let text = format_number(value);
                if item.def.unit.trim().is_empty() {
                    text
                } else {
                    format!("{text} {}", item.def.unit.trim())
                }
            })
            .unwrap_or_else(|| "—".to_string());
        let style = if is_selected {
            Style::new().fg(p.strong).bg(p.selection_row)
        } else if item.busy {
            st(p.muted)
        } else {
            st(p.text)
        };
        view.print(text_left, row_rect.y, marker, style);
        let value_w = (text_width(&value_text) as u16).min(text_right.saturating_sub(text_left));
        let value_x = text_right.saturating_sub(value_w);
        let name_x = text_left.saturating_add(2);
        let name_w = value_x.saturating_sub(name_x.saturating_add(1));
        if name_w > 0 {
            view.print(
                name_x,
                row_rect.y,
                &TableState::clip_text(&item.def.name, name_w),
                style,
            );
        }
        if value_w > 0 {
            view.print(
                value_x,
                row_rect.y,
                &TableState::clip_text(&value_text, value_w),
                style,
            );
        }
        ui.hits.push((
            row_rect,
            Hit::Calibration(CalibrationAction::Select(item.def.id)),
        ));
    }
    if scrollable {
        scroll.draw_scrollbar(
            view,
            Rect::new(rect.right().saturating_sub(1), rect.y, 1, rect.h),
            &p.scrollbar_style(),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_def_form(
    ui: &mut Ui,
    view: &mut View<'_>,
    rect: Rect,
    draft: &CalibrationDefDraft,
    p: &Palette,
    ticks: u64,
    error: &str,
) {
    if rect.is_empty() {
        return;
    }
    let x0 = rect.x;
    let right = rect.right();
    let bottom = rect.bottom();
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let label_w = form::label_column_width([
        "名称",
        "地址",
        "系数",
        "偏移",
        "单位",
        "最小",
        "最大",
        "数据类型",
        "字节序",
        "只读",
    ]);
    let field_x = x0 + label_w;
    let field_w = right.saturating_sub(field_x).clamp(6, 30);
    let field_rect = |y: u16| Rect::new(field_x, y, field_w, 1);
    let mut y = rect.y;
    view.print(
        x0,
        y,
        if draft.id.is_some() {
            "编辑 VALUE 定义"
        } else {
            "新建 VALUE 定义"
        },
        Style::new().fg(p.strong).bold(),
    );
    y += 1;
    let fields = [
        DefField::Name,
        DefField::Address,
        DefField::Factor,
        DefField::Offset,
        DefField::Unit,
        DefField::Min,
        DefField::Max,
    ];
    for field in fields {
        if y >= bottom {
            return;
        }
        view.print(x0, y, field.label(), st(p.muted));
        draw_field(
            ui,
            view,
            field_rect(y),
            draft.field(field),
            CalibrationInput::Def(field),
            p,
            ticks,
        );
        y += 1;
    }
    if y >= bottom {
        return;
    }
    view.print(x0, y, "数据类型", st(p.muted));
    let type_label = format!("{} ▾", draft.value_type.label());
    let type_w = (text_width(&type_label) as u16 + 2).min(field_w);
    draw_button(
        ui,
        view,
        Rect::new(field_x, y, type_w, 1),
        &type_label,
        btn,
        CalibrationAction::DefTypeMenu,
        true,
        p,
    );
    y += 1;
    if y >= bottom {
        return;
    }
    view.print(x0, y, "字节序", st(p.muted));
    let endian_label = format!("{} ▾", draft.endian.label());
    let endian_w = (text_width(&endian_label) as u16 + 2).min(field_w);
    draw_button(
        ui,
        view,
        Rect::new(field_x, y, endian_w, 1),
        &endian_label,
        btn,
        CalibrationAction::EndianMenu,
        true,
        p,
    );
    y += 1;
    if y >= bottom {
        return;
    }
    view.print(x0, y, "只读", st(p.muted));
    let check_label = "只读";
    let check_w = theme::checkbox_width(check_label).min(right.saturating_sub(field_x));
    let check_rect = Rect::new(field_x, y, check_w, 1);
    theme::render_checkbox(
        view,
        check_rect,
        check_label,
        draft.read_only,
        Style::new().fg(p.text).bg(p.panel),
        true,
    );
    ui.hits.push((
        check_rect,
        Hit::Calibration(CalibrationAction::ToggleReadOnly),
    ));
    y += 1;
    if y + 2 < bottom {
        y += 1;
    }
    if y < bottom {
        let mut bx = x0;
        auto_button(
            ui,
            view,
            &mut bx,
            right,
            y,
            "保存",
            primary,
            CalibrationAction::SaveDef,
            true,
            p,
        );
        auto_button(
            ui,
            view,
            &mut bx,
            right,
            y,
            "取消",
            btn,
            CalibrationAction::CancelDef,
            true,
            p,
        );
        y += 1;
    }
    if !error.is_empty() && y < bottom {
        view.print(
            x0,
            y,
            &TableState::clip_text(&format!("! {error}"), right.saturating_sub(x0)),
            Style::new().fg(p.error).bold(),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_value_detail(
    ui: &mut Ui,
    view: &mut View<'_>,
    rect: Rect,
    item: &crate::ccp::CalibrationValueView,
    raw_text: &str,
    phys_text: &str,
    p: &Palette,
    ticks: u64,
) {
    if rect.is_empty() {
        return;
    }
    let x = rect.x;
    let right = rect.right();
    let bottom = rect.bottom();
    let mut y = rect.y;
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let label_w =
        form::label_column_width(["地址", "类型", "换算", "范围", "基线", "原始值", "物理值"]);
    let field_x = x + label_w;
    let value_x = field_x.saturating_add(1);
    let field_w = right.saturating_sub(field_x).saturating_sub(1).clamp(8, 30);
    view.print(
        x,
        y,
        &TableState::clip_text(&item.def.name, rect.w),
        Style::new().fg(p.strong).bold(),
    );
    y += 1;

    let info = |y: u16, label: &str, value: &str, style: Style, view: &mut View<'_>| {
        view.print(
            x,
            y,
            &TableState::clip_text(label, label_w.saturating_sub(1)),
            st(p.muted),
        );
        view.print(
            value_x,
            y,
            &TableState::clip_text(value, right.saturating_sub(value_x)),
            style,
        );
    };

    if y < bottom {
        let access = if item.def.read_only {
            "只读"
        } else {
            "读写"
        };
        info(
            y,
            "地址",
            &format!("0x{:08X}", item.def.address),
            st(p.text),
            view,
        );
        y += 1;
        if y < bottom {
            info(
                y,
                "类型",
                &format!(
                    "{} {} · {}",
                    item.def.value_type.label(),
                    item.def.endian.label(),
                    access
                ),
                st(p.text),
                view,
            );
            y += 1;
        }
    }
    if y < bottom {
        let unit = item.def.unit.trim();
        let scaling = if unit.is_empty() {
            format!(
                "x{} y{}",
                format_number(item.def.factor),
                format_number(item.def.offset)
            )
        } else {
            format!(
                "x{} y{} {}",
                format_number(item.def.factor),
                format_number(item.def.offset),
                unit
            )
        };
        info(y, "换算", &scaling, st(p.text), view);
        y += 1;
    }
    if y < bottom {
        let range = match (item.def.min, item.def.max) {
            (Some(min), Some(max)) => format!("{}..{}", format_number(min), format_number(max)),
            (Some(min), None) => format!(">= {}", format_number(min)),
            (None, Some(max)) => format!("<= {}", format_number(max)),
            (None, None) => "—".to_string(),
        };
        info(y, "范围", &range, st(p.text), view);
        y += 1;
    }
    if y < bottom {
        let baseline = match (&item.baseline_physical, &item.baseline_text) {
            (Some(phys), raw) => {
                let unit = item.def.unit.trim();
                let raw = raw.clone().unwrap_or_default();
                if unit.is_empty() {
                    format!("{}（原始值 {}）", format_number(*phys), raw)
                } else {
                    format!("{} {}（原始值 {}）", format_number(*phys), unit, raw)
                }
            }
            (None, _) => "—（请先读取）".to_string(),
        };
        info(
            y,
            "基线",
            &baseline,
            if item.baseline.is_some() {
                st(p.text)
            } else {
                st(p.dim)
            },
            view,
        );
        y += 1;
    }
    if y < bottom {
        view.print(
            x,
            y,
            &TableState::clip_text("原始值", label_w.saturating_sub(1)),
            st(p.muted),
        );
        draw_field(
            ui,
            view,
            Rect::new(field_x, y, field_w, 1),
            raw_text,
            CalibrationInput::Raw,
            p,
            ticks,
        );
        y += 1;
    }
    if y < bottom {
        view.print(
            x,
            y,
            &TableState::clip_text("物理值", label_w.saturating_sub(1)),
            st(p.muted),
        );
        draw_field(
            ui,
            view,
            Rect::new(field_x, y, field_w, 1),
            phys_text,
            CalibrationInput::Phys,
            p,
            ticks,
        );
        y += 1;
    }
    if y + 2 < bottom {
        y += 1;
    }
    if y < bottom {
        let id = item.def.id;
        let buttons = [
            ("读取", btn, CalibrationAction::Read(id), true),
            (
                "写入原始值",
                primary,
                CalibrationAction::WriteRaw(id),
                !item.def.read_only,
            ),
            (
                "写入物理值",
                primary,
                CalibrationAction::WritePhysical(id),
                !item.def.read_only,
            ),
            (
                "恢复",
                btn,
                CalibrationAction::Restore(id),
                item.baseline.is_some() && !item.def.read_only,
            ),
        ];
        let mut bx = x;
        let mut by = y;
        for (label, style, action, enabled) in buttons {
            let w = text_width(label) as u16 + 2;
            if bx > x && bx + w > right {
                bx = x;
                by += 1;
            }
            if by >= bottom {
                break;
            }
            if bx + w <= right {
                draw_button(
                    ui,
                    view,
                    Rect::new(bx, by, w, 1),
                    label,
                    style,
                    action,
                    enabled,
                    p,
                );
                bx += w + 1;
            }
        }
        y = by.saturating_add(1);
    }
    if !item.error.is_empty() && y < bottom {
        let style = Style::new().fg(p.error).bold();
        for line in wrap_text(&format!("! {}", item.error), rect.w.max(8)) {
            if y >= bottom {
                break;
            }
            view.print(x, y, &TableState::clip_text(&line, rect.w), style);
            y += 1;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_calibration_panel(
    app: &Session,
    ui: &mut Ui,
    view: &mut View<'_>,
    key: PanelKey,
    content: Rect,
    p: &Palette,
) {
    if content.w < 16 || content.h < 4 {
        return;
    }
    view.fill_bg(content, p.panel);
    let cal_view = app.snap.calibration.clone();
    sync_calibration_ui(ui, &cal_view);
    let ticks = ui.ticks;
    let x0 = content.x + 1;
    let right = content.right().saturating_sub(1);
    let bottom = content.bottom();
    let btn = Style::new().fg(p.text).bg(p.button);
    let mut y = content.y;

    // Connection settings: bus, CRO/DTO ids, station address. actions live
    // in the slot header so this row stays a plain settings form.
    let mut x = x0;
    let bus_name = app
        .snap
        .channels
        .get(usize::from(cal_view.config.bus))
        .map(|channel| channel.name.clone())
        .unwrap_or_else(|| format!("CAN{}", cal_view.config.bus + 1));
    let bus_label = format!("{bus_name} ▾");
    let bus_w = (text_width(&bus_label) as u16 + 2).min(right.saturating_sub(x0).max(1));
    if x + bus_w <= right {
        draw_button(
            ui,
            view,
            Rect::new(x, y, bus_w, 1),
            &bus_label,
            btn,
            CalibrationAction::BusMenu,
            true,
            p,
        );
        x += bus_w + 2;
    }
    draw_labeled_field(
        ui,
        view,
        &mut x,
        y,
        right,
        "CRO",
        &format!("0x{:X}", cal_view.config.cro_id),
        CalibrationInput::Cro,
        9,
        p,
        ticks,
    );
    draw_labeled_field(
        ui,
        view,
        &mut x,
        y,
        right,
        "DTO",
        &format!("0x{:X}", cal_view.config.dto_id),
        CalibrationInput::Dto,
        9,
        p,
        ticks,
    );
    draw_labeled_field(
        ui,
        view,
        &mut x,
        y,
        right,
        "站地址",
        &cal_view.config.station_address.to_string(),
        CalibrationInput::Station,
        5,
        p,
        ticks,
    );
    y += 1;

    // Connection state line, matching the state-first layout of other panels.
    if y < bottom {
        let mut status = cal_view.connection_label();
        if cal_view.pending > 0 {
            status.push_str(&format!(" · 待处理 {}", cal_view.pending));
        }
        let style = if cal_view.connected {
            Style::new().fg(p.accent).bold()
        } else if cal_view.connecting {
            st(p.warning)
        } else {
            st(p.muted)
        };
        view.print(
            x0,
            y,
            &TableState::clip_text(&format!("状态：{status}"), right.saturating_sub(x0)),
            style,
        );
        y += 1;
    }

    // Inline feedback/error line; omitted when idle so the body stays tight.
    let (message, message_style) = if !ui.calibration.error.is_empty() {
        (
            ui.calibration.error.clone(),
            Style::new().fg(p.error).bold(),
        )
    } else if !cal_view.error.is_empty() {
        (cal_view.error.clone(), Style::new().fg(p.error).bold())
    } else {
        (ui.calibration.notice.clone(), st(p.muted))
    };
    if !message.is_empty() && y < bottom {
        view.print(
            x0,
            y,
            &TableState::clip_text(&message, right.saturating_sub(x0)),
            message_style,
        );
        y += 1;
    }

    if y < bottom {
        view.hline(x0, y, right.saturating_sub(x0), Line::thin(p.border_soft));
        y += 1;
    }
    let body = Rect::new(x0, y, right.saturating_sub(x0), bottom.saturating_sub(y));
    if body.is_empty() || body.w < 8 || body.h == 0 {
        return;
    }

    if let Some(draft) = ui.calibration.form.clone() {
        let error = ui.calibration.error.clone();
        draw_def_form(ui, view, body, &draft, p, ticks, &error);
        return;
    }

    let split = ((body.w * 2) / 5)
        .clamp(16, 36)
        .min(body.w.saturating_sub(1));
    let left = Rect::new(body.x, body.y, split, body.h);
    let rule_x = body.x + split;
    if rule_x < body.right() {
        view.vline(rule_x, body.y, body.h, Line::thin(p.border_soft));
    }
    let detail_x = rule_x.saturating_add(2);
    let detail = Rect::new(
        detail_x,
        body.y,
        body.right().saturating_sub(detail_x),
        body.h,
    );
    let selected = ui.calibration.selected;
    draw_value_list(ui, view, key, left, &cal_view, selected, p);
    if detail.w < 8 {
        return;
    }
    if let Some(item) =
        selected.and_then(|id| cal_view.values.iter().find(|value| value.def.id == id))
    {
        let raw_text = ui.calibration.raw_text.clone();
        let phys_text = ui.calibration.phys_text.clone();
        draw_value_detail(ui, view, detail, item, &raw_text, &phys_text, p, ticks);
    } else {
        view.print(
            detail.x,
            detail.y,
            &TableState::clip_text("选择一条 VALUE 或使用页眉中的 新 VALUE", detail.w),
            st(p.muted),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App as Session;
    use crate::native::app::{DockLayout, first_ref};

    fn calibration_app() -> NativeApp {
        let mut native = NativeApp::new();
        native.session = Session::headless();
        native.ensure_windows();
        native.ui.dock = DockLayout::single(Some(first_ref(
            &native.session,
            super::super::app::PanelKind::Calibration,
        )));
        native
    }

    fn render(native: &mut NativeApp, w: u16, h: u16) -> String {
        let mut buffer = canvat::Buffer::new(w, h);
        {
            let mut view = buffer.view();
            super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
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
    }

    #[test]
    fn calibration_panel_renders_connection_bar_actions_and_empty_state() {
        let mut native = calibration_app();
        for (w, h) in [(140u16, 40u16), (112, 32)] {
            let out = render(&mut native, w, h);
            assert!(out.contains("标定"), "{out}");
            assert!(out.contains("CRO"), "{out}");
            assert!(out.contains("DTO"), "{out}");
            assert!(out.contains("站地址"), "{out}");
            assert!(out.contains("建立连接"), "{out}");
            assert!(out.contains("读取全部"), "{out}");
            assert!(out.contains("恢复全部"), "{out}");
            assert!(out.contains("新 VALUE"), "{out}");
            assert!(out.contains("编辑"), "{out}");
            assert!(out.contains("删除"), "{out}");
            assert!(out.contains("加载 A2L"), "{out}");
        }
        let narrow = render(&mut native, 64, 24);
        assert!(narrow.contains("标定"), "{narrow}");
        assert!(narrow.contains("CRO"), "{narrow}");
        assert!(narrow.contains("状态：已断开"), "{narrow}");
        assert!(narrow.contains("无 VALUE 定义"), "{narrow}");
        let out = render(&mut native, 140, 40);
        assert!(out.contains("无 VALUE 定义"), "{out}");
    }

    #[test]
    fn calibration_display_and_active_input_align_numbers() {
        let mut native = calibration_app();
        native.execute_calibration_action(CalibrationAction::StartAdd);
        if let Some(form) = native.ui.calibration.form.as_mut() {
            form.name = "EngSpd".to_string();
            form.address = "0x1000".to_string();
            form.factor = "1".to_string();
            form.offset = "0".to_string();
        }
        native.execute_calibration_action(CalibrationAction::SaveDef);
        let id = native.session.snap.calibration.config.values[0].id;
        let config = native.session.snap.calibration.config.clone();
        let baselines = BTreeMap::from([(id, 500u16.to_be_bytes().to_vec())]);
        let current = BTreeMap::from([(id, 500u16.to_be_bytes().to_vec())]);
        native.session.send(BusCommand::CalibrationSetConfig {
            config,
            baselines,
            current,
        });
        native.session.settle();
        native.ui.calibration.selected = Some(id);

        let find_col = |native: &mut NativeApp, row_needle: &str| -> u16 {
            let (w, h) = (120u16, 34u16);
            let mut buffer = canvat::Buffer::new(w, h);
            {
                let mut view = buffer.view();
                super::super::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            for y in 0..h {
                let row: String = (0..w)
                    .map(|x| buffer.cell(x, y).ch)
                    .filter(|ch| *ch != '\0')
                    .collect();
                if row.contains(row_needle) {
                    for x in 0..w.saturating_sub(2) {
                        if buffer.cell(x, y).ch == '5'
                            && buffer.cell(x + 1, y).ch == '0'
                            && buffer.cell(x + 2, y).ch == '0'
                        {
                            return x;
                        }
                    }
                }
            }
            panic!("missing {row_needle} row/value");
        };

        let baseline_col = find_col(&mut native, "基线");
        let inactive_col = find_col(&mut native, "原始值");
        assert_eq!(
            inactive_col, baseline_col,
            "inactive input aligns with display"
        );
        native.execute_calibration_action(CalibrationAction::StartInput(CalibrationInput::Raw));
        let active_col = find_col(&mut native, "原始值");
        assert_eq!(active_col, baseline_col, "active input aligns with display");
    }

    #[test]
    fn calibration_actions_add_edit_delete_and_round_trip_workspace() {
        let mut native = calibration_app();
        native.execute_calibration_action(CalibrationAction::StartAdd);
        let out = render(&mut native, 140, 40);
        assert!(out.contains("新建 VALUE 定义"), "{out}");
        assert!(out.contains("数据类型"), "{out}");
        assert!(out.contains("只读"), "{out}");
        assert!(out.contains("保存"), "{out}");
        if let Some(form) = native.ui.calibration.form.as_mut() {
            form.name = "EngSpd".to_string();
            form.address = "0x1000".to_string();
            form.factor = "0.25".to_string();
            form.offset = "-40".to_string();
            form.unit = "rpm".to_string();
            form.min = "-40".to_string();
            form.max = "1000".to_string();
        }
        native.execute_calibration_action(CalibrationAction::SaveDef);
        let cal = &native.session.snap.calibration;
        assert_eq!(cal.config.values.len(), 1);
        let id = cal.config.values[0].id;
        assert_eq!(cal.config.values[0].name, "EngSpd");
        assert_eq!(cal.config.values[0].address, 0x1000);
        assert_eq!(cal.config.values[0].factor, 0.25);
        assert_eq!(cal.config.values[0].min, Some(-40.0));
        assert!(native.ui.calibration.form.is_none());

        let out = render(&mut native, 140, 40);
        assert!(out.contains("EngSpd"), "{out}");
        assert!(out.contains("原始值"), "{out}");
        assert!(out.contains("物理值"), "{out}");
        assert!(out.contains("写入原始值"), "{out}");
        assert!(out.contains("写入物理值"), "{out}");

        native.execute_calibration_action(CalibrationAction::StartEdit);
        if let Some(form) = native.ui.calibration.form.as_mut() {
            form.name = "EngineSpeed".to_string();
        }
        native.execute_calibration_action(CalibrationAction::SaveDef);
        assert_eq!(
            native.session.snap.calibration.config.values[0].name,
            "EngineSpeed"
        );

        let config = native.session.snap.calibration.config.clone();
        let baselines = BTreeMap::from([(id, vec![0x0F, 0xA0])]);
        let current = BTreeMap::from([(id, vec![0x0F, 0xA1])]);
        native.session.send(BusCommand::CalibrationSetConfig {
            config,
            baselines,
            current,
        });
        native.session.settle();
        save_calibration_state(&mut native.session, &native.ui);
        let workspace = native
            .session
            .project_workspace
            .clone()
            .expect("workspace saved");
        assert!(workspace.get(CALIBRATION_FORMAT_KEY).is_some());

        let mut loaded = NativeApp::new();
        loaded.session = Session::headless();
        loaded.session.project_workspace = Some(workspace);
        load_calibration_state(&mut loaded.session, &mut loaded.ui);
        let view = &loaded.session.snap.calibration;
        assert_eq!(view.config.values.len(), 1);
        assert_eq!(view.config.values[0].name, "EngineSpeed");
        assert_eq!(view.values[0].baseline, Some(vec![0x0F, 0xA0]));
        assert_eq!(view.values[0].raw, Some(vec![0x0F, 0xA1]));
        assert!(view.values[0].modified);

        loaded.ui.calibration.selected = Some(id);
        loaded.execute_calibration_action(CalibrationAction::Delete);
        assert!(loaded.session.snap.calibration.config.values.is_empty());
    }

    #[test]
    fn calibration_input_validation_and_connect_requires_measurement() {
        let mut native = calibration_app();
        native.execute_calibration_action(CalibrationAction::StartInput(CalibrationInput::Cro));
        if let Some((_, input)) = native.ui.calibration.input.as_mut() {
            input.set_text("0x610");
        }
        assert!(native.commit_calibration_input());
        assert_eq!(native.session.snap.calibration.config.cro_id, 0x610);

        native.execute_calibration_action(CalibrationAction::StartInput(CalibrationInput::Cro));
        if let Some((_, input)) = native.ui.calibration.input.as_mut() {
            input.set_text("nope");
        }
        assert!(!native.commit_calibration_input());
        assert!(native.ui.calibration.error.contains("CAN id"));
        assert!(native.ui.calibration.input.is_some());
        native.ui.calibration.input = None;

        native.execute_calibration_action(CalibrationAction::StartInput(CalibrationInput::Station));
        if let Some((_, input)) = native.ui.calibration.input.as_mut() {
            input.set_text("70000");
        }
        assert!(!native.commit_calibration_input());
        assert!(native.ui.calibration.error.contains("站地址"));
        native.ui.calibration.input = None;

        native.execute_calibration_action(CalibrationAction::Connect);
        assert!(
            native
                .session
                .snap
                .calibration
                .error
                .contains("start the measurement"),
            "{}",
            native.session.snap.calibration.error
        );
        let out = render(&mut native, 140, 40);
        assert!(out.contains("start the measurement"), "{out}");
    }

    #[test]
    fn calibration_form_rejects_duplicate_names_and_raw_write_validates_input() {
        let mut native = calibration_app();
        native.execute_calibration_action(CalibrationAction::StartAdd);
        if let Some(form) = native.ui.calibration.form.as_mut() {
            form.name = "Value".to_string();
            form.address = "0x10".to_string();
        }
        native.execute_calibration_action(CalibrationAction::SaveDef);
        let id = native.session.snap.calibration.config.values[0].id;
        native.execute_calibration_action(CalibrationAction::StartAdd);
        if let Some(form) = native.ui.calibration.form.as_mut() {
            form.name = "Value".to_string();
            form.address = "0x20".to_string();
        }
        native.execute_calibration_action(CalibrationAction::SaveDef);
        assert!(native.ui.calibration.error.contains("重复"));
        assert!(native.ui.calibration.form.is_some());
        native.execute_calibration_action(CalibrationAction::CancelDef);

        native.ui.calibration.selected = Some(id);
        native.ui.calibration.synced = None;
        native.ui.calibration.raw_text = "abc".to_string();
        native.execute_calibration_action(CalibrationAction::WriteRaw(id));
        assert!(native.ui.calibration.error.contains("原始值"));
        native.ui.calibration.raw_text = "10".to_string();
        native.ui.calibration.phys_text = "notanumber".to_string();
        native.execute_calibration_action(CalibrationAction::WritePhysical(id));
        assert!(native.ui.calibration.error.contains("物理值"));
    }

    const A2L_FIXTURE: &str = r#"
        ASAP2_VERSION 1 31
        /begin PROJECT Demo "synthetic test"
          /begin MODULE Ecu "synthetic"
            /begin MOD_COMMON ""
              BYTE_ORDER MSB_FIRST
            /end MOD_COMMON
            /begin COMPU_METHOD CM_Speed "speed" RAT_FUNC "%6.2" "rpm"
              COEFFS 0 2 10 0 0 4
            /end COMPU_METHOD
            /begin COMPU_METHOD CM_Direct "direct" IDENTICAL "%6.0" "count"
            /end COMPU_METHOD
            /begin RECORD_LAYOUT Scalar_F32
              FNC_VALUES 1 FLOAT32_IEEE COLUMN_DIR DIRECT
            /end RECORD_LAYOUT
            /begin RECORD_LAYOUT Scalar_U16
              FNC_VALUES 1 UWORD COLUMN_DIR DIRECT
            /end RECORD_LAYOUT
            /begin CHARACTERISTIC EngineSpeed "engine speed" VALUE 0x1000 Scalar_F32 0 CM_Speed -100 500
              READ_ONLY
            /end CHARACTERISTIC
            /begin CHARACTERISTIC Counter "counter" VALUE 0x2000 Scalar_U16 0 CM_Direct 0 65535
            /end CHARACTERISTIC
            /begin CHARACTERISTIC Curve "curve" CURVE 0x3000 Scalar_U16 0 CM_Direct 0 10
            /end CHARACTERISTIC
          /end MODULE
        /end PROJECT
    "#;

    fn temp_a2l(label: &str, text: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "roxy_can_test_{}_{}.a2l",
            std::process::id(),
            label
        ));
        std::fs::write(&path, text).expect("write temp A2L");
        path
    }

    #[test]
    fn a2l_import_replaces_definitions_clears_runtime_state_and_persists() {
        let mut native = calibration_app();
        let old_def = CalibrationValueDef {
            id: 1,
            name: "Old".to_string(),
            address: 0x10,
            value_type: CalibrationValueType::U16,
            endian: ByteOrder::Big,
            factor: 1.0,
            offset: 0.0,
            unit: String::new(),
            min: None,
            max: None,
            read_only: false,
        };
        native.session.send(BusCommand::CalibrationSetConfig {
            config: CalibrationConfig {
                values: vec![old_def],
                ..Default::default()
            },
            baselines: BTreeMap::from([(1, vec![0xAA])]),
            current: BTreeMap::from([(1, vec![0xBB])]),
        });
        native.session.settle();
        assert_eq!(
            native.session.snap.calibration.values[0].raw,
            Some(vec![0xBB])
        );

        let path = temp_a2l("import_success", A2L_FIXTURE);
        assert!(native.import_a2l_path(&path));
        let _ = std::fs::remove_file(&path);

        let view = &native.session.snap.calibration;
        assert_eq!(view.config.values.len(), 2);
        let speed = &view.config.values[0];
        assert_eq!(speed.id, 1);
        assert_eq!(speed.name, "EngineSpeed");
        assert_eq!(speed.address, 0x1000);
        assert_eq!(speed.value_type, CalibrationValueType::F32);
        assert_eq!(speed.endian, ByteOrder::Big);
        assert_eq!(speed.factor, 0.5);
        assert_eq!(speed.offset, 2.5);
        assert_eq!(speed.unit, "rpm");
        assert_eq!(speed.min, Some(-100.0));
        assert_eq!(speed.max, Some(500.0));
        assert!(speed.read_only);

        let counter = &view.config.values[1];
        assert_eq!(counter.id, 2);
        assert_eq!(counter.name, "Counter");
        assert_eq!(counter.address, 0x2000);
        assert_eq!(counter.value_type, CalibrationValueType::U16);
        assert_eq!(counter.factor, 1.0);
        assert_eq!(counter.offset, 0.0);
        assert_eq!(counter.unit, "count");
        assert_eq!(counter.min, Some(0.0));
        assert_eq!(counter.max, Some(65535.0));
        assert!(!counter.read_only);

        assert!(
            view.values
                .iter()
                .all(|value| value.raw.is_none() && value.baseline.is_none()),
            "old runtime bytes must not attach to imported definitions"
        );
        assert_eq!(native.ui.calibration.selected, Some(1));
        assert!(
            native
                .ui
                .calibration
                .notice
                .contains("导入 2 个 VALUE 定义")
        );
        assert!(native.ui.calibration.notice.contains("跳过 1 个：Curve"));
        let out = render(&mut native, 140, 40);
        assert!(out.contains("EngineSpeed"), "{out}");
        assert!(out.contains("加载 A2L"), "{out}");
        assert!(out.contains("导入 2 个 VALUE"), "{out}");

        save_calibration_state(&mut native.session, &native.ui);
        let workspace = native
            .session
            .project_workspace
            .clone()
            .expect("workspace saved");
        let mut loaded = NativeApp::new();
        loaded.session = Session::headless();
        loaded.session.project_workspace = Some(workspace);
        load_calibration_state(&mut loaded.session, &mut loaded.ui);
        let loaded_view = &loaded.session.snap.calibration;
        assert_eq!(loaded_view.config.values.len(), 2);
        assert_eq!(loaded_view.config.values[0].name, "EngineSpeed");
        assert_eq!(loaded_view.config.values[1].name, "Counter");
    }

    #[test]
    fn a2l_import_errors_leave_existing_definitions_unchanged() {
        let mut native = calibration_app();
        native.execute_calibration_action(CalibrationAction::StartAdd);
        if let Some(form) = native.ui.calibration.form.as_mut() {
            form.name = "Existing".to_string();
            form.address = "0x10".to_string();
        }
        native.execute_calibration_action(CalibrationAction::SaveDef);
        let before = native.session.snap.calibration.config.clone();
        assert_eq!(before.values.len(), 1);

        let path = temp_a2l("import_unterminated", "/begin MODULE Ecu /* never closed");
        assert!(!native.import_a2l_path(&path));
        let _ = std::fs::remove_file(&path);
        assert!(native.ui.calibration.error.contains("未闭合"));
        assert_eq!(native.session.snap.calibration.config, before);
        assert!(render(&mut native, 140, 40).contains("未闭合"));

        let path = temp_a2l(
            "import_no_values",
            r#"
            /begin MODULE Ecu ""
              /begin COMPU_METHOD CM "id" IDENTICAL "%6.0" ""
              /end COMPU_METHOD
              /begin RECORD_LAYOUT Scalar_U16
                FNC_VALUES 1 UWORD COLUMN_DIR DIRECT
              /end RECORD_LAYOUT
              /begin CHARACTERISTIC Curve "curve" CURVE 0x10 Scalar_U16 0 CM 0 10
              /end CHARACTERISTIC
            /end MODULE
            "#,
        );
        assert!(!native.import_a2l_path(&path));
        let _ = std::fs::remove_file(&path);
        assert!(
            native
                .ui
                .calibration
                .error
                .contains("没有受支持的 VALUE 定义")
        );
        assert!(native.ui.calibration.error.contains("CURVE"));
        assert_eq!(native.session.snap.calibration.config, before);

        let path = temp_a2l(
            "import_duplicate",
            r#"
            /begin MODULE Ecu ""
              /begin COMPU_METHOD CM "id" IDENTICAL "%6.0" ""
              /end COMPU_METHOD
              /begin RECORD_LAYOUT Scalar_U16
                FNC_VALUES 1 UWORD COLUMN_DIR DIRECT
              /end RECORD_LAYOUT
              /begin CHARACTERISTIC Dup "one" VALUE 0x10 Scalar_U16 0 CM 0 10
              /end CHARACTERISTIC
              /begin CHARACTERISTIC dup "two" VALUE 0x20 Scalar_U16 0 CM 0 10
              /end CHARACTERISTIC
            /end MODULE
            "#,
        );
        assert!(!native.import_a2l_path(&path));
        let _ = std::fs::remove_file(&path);
        assert!(native.ui.calibration.error.contains("重复"));
        assert_eq!(native.session.snap.calibration.config, before);
    }

    #[test]
    fn a2l_import_requires_closed_form_and_disconnected_session() {
        let mut native = calibration_app();
        native.execute_calibration_action(CalibrationAction::StartAdd);
        native.execute_calibration_action(CalibrationAction::LoadA2l);
        assert!(
            native
                .ui
                .calibration
                .error
                .contains("保存或取消 VALUE 表单")
        );
        let path = temp_a2l("import_blocked", A2L_FIXTURE);
        assert!(!native.import_a2l_path(&path));
        assert!(native.ui.calibration.error.contains("保存或取消"));
        assert!(native.session.snap.calibration.config.values.is_empty());
        native.execute_calibration_action(CalibrationAction::CancelDef);

        native.session.start_virtual();
        native.session.settle();
        assert!(native.session.snap.measuring);
        native.execute_calibration_action(CalibrationAction::Connect);
        assert!(
            native.session.snap.calibration.connecting || native.session.snap.calibration.connected
        );
        assert!(!native.import_a2l_path(&path));
        let _ = std::fs::remove_file(&path);
        assert!(
            native
                .ui
                .calibration
                .error
                .contains("加载 A2L 文件前请先断开连接")
        );
        assert!(native.session.snap.calibration.config.values.is_empty());
    }

    #[test]
    fn sample_project_calibration_controls_script_flash_interval() {
        let dir = std::env::temp_dir().join(format!(
            "roxy_can_sample_calibration_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let mut native = NativeApp::new();
        native.session = Session::headless();
        native.ensure_windows();
        native.open_project_path(&project);

        let cal = &native.session.snap.calibration;
        assert_eq!(cal.config.values.len(), 1);
        let value_id = cal.config.values[0].id;
        assert_eq!(cal.config.values[0].name, "FlashInterval");
        assert_eq!(cal.config.values[0].address, 0x2000);
        assert_eq!(cal.config.values[0].unit, "ms");
        assert_eq!(native.ui.calibration.selected, Some(value_id));
        assert!(
            native
                .ui
                .dock
                .visible_slot_ids()
                .into_iter()
                .any(|slot| native
                    .ui
                    .dock
                    .slot(slot)
                    .and_then(|slot| slot.panel)
                    .is_some_and(|panel| panel.kind == super::super::app::PanelKind::Calibration)),
            "sample workspace opens with the Calibration panel visible"
        );
        let page = native.ui.panel_book.active().expect("panel page");
        assert_eq!(page.name, "Car lights");
        let button_id = page
            .widgets
            .iter()
            .find(|widget| widget.get("kind").and_then(|v| v.as_str()) == Some("button"))
            .and_then(|widget| widget.get("id"))
            .and_then(|id| id.as_str())
            .expect("toggle button")
            .to_string();
        for (w, h) in [(140u16, 36u16), (112, 32)] {
            let out = render(&mut native, w, h);
            assert!(out.contains("标定"), "{out}");
            assert!(out.contains("FlashInterval"), "{out}");
            assert!(out.contains("信号曲线"), "{out}");
            assert!(out.contains("报文列表"), "{out}");
            assert!(out.contains("报文"), "{out}");
            assert!(out.contains("数值"), "{out}");
        }
        native.ui.shell_mode = super::super::panel::ShellMode::Panel;
        let out = render(&mut native, 112, 32);
        assert!(out.contains("Toggle lights"), "{out}");
        assert!(out.contains("Left light"), "{out}");
        assert!(out.contains("Right light"), "{out}");
        native.ui.shell_mode = super::super::panel::ShellMode::Standard;

        native.session.start_virtual();
        let mut now = 0u64;
        let advance = |native: &mut NativeApp, now: &mut u64, ticks: u64| {
            for _ in 0..ticks {
                *now += 10_000;
                native.session.advance_clock(*now);
                native.session.tick(*now);
            }
        };
        advance(&mut native, &mut now, 20);
        native.execute_calibration_action(CalibrationAction::Connect);
        advance(&mut native, &mut now, 100);
        assert!(
            native.session.snap.calibration.connected,
            "connect: {:?}",
            native.session.snap.calibration.error
        );
        let out = render(&mut native, 140, 36);
        assert!(out.contains("已连接 · CCP 2.1 · SIM"), "{out}");
        assert!(
            !out.contains("正在连接…"),
            "completion replaces the in-progress notice: {out}"
        );
        native.execute_calibration_action(CalibrationAction::ReadAll);
        advance(&mut native, &mut now, 20);
        let view = &native.session.snap.calibration;
        assert_eq!(view.values[0].physical, Some(500.0));
        assert_eq!(view.values[0].baseline, Some(vec![0xF4, 0x01]));
        let out = render(&mut native, 140, 36);
        assert!(
            out.contains("读取 FlashInterval = 500 ms（原始值 500）"),
            "{out}"
        );

        native.ui.calibration.phys_text = "200".to_string();
        native.execute_calibration_action(CalibrationAction::WritePhysical(value_id));
        advance(&mut native, &mut now, 20);
        let view = &native.session.snap.calibration;
        assert_eq!(
            view.values[0].physical,
            Some(200.0),
            "write: {:?}",
            view.values[0].error
        );
        let out = render(&mut native, 140, 36);
        assert!(
            out.contains("已写入 FlashInterval = 200 ms（原始值 200） · 读回校验通过"),
            "{out}"
        );

        let pressed_at = now;
        native.execute_panel_action(super::super::panel::PanelShellAction::WidgetPress(
            button_id,
        ));
        advance(&mut native, &mut now, 40);
        let mut saw_on = false;
        let mut saw_off = false;
        for frame in native.session.snap.trace.iter() {
            if frame.id != 0x502 || frame.t_us <= pressed_at {
                continue;
            }
            if frame.data[0] == 3 {
                saw_on = true;
            } else if frame.data[0] == 0 && saw_on {
                saw_off = true;
            }
        }
        assert!(saw_on, "pressing the panel button switches the lights on");
        assert!(
            saw_off,
            "the calibrated 200 ms interval toggles the lights within 400 ms"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
