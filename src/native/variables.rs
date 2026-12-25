//! Variables window: System Variables, Computed channels and BandSets.

use canvat::{
    Key, KeyEvent, Line, MouseButton, MouseEvent, MouseKind, Rect, Style, TableState,
    TextInputOptions, TextInputState, View, text_width,
};

use super::app::{Hit, MenuAction, Modal, NativeApp, Ui};
use super::form;
use super::model;
use super::theme::{Palette, Role, role_style, st};
use crate::app::App as Session;
use crate::band::{Band, BandSet};
use crate::bus::{BusCommand, SysVarDef};
use crate::derived::{DerivedDef, DerivedSource};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VariablesTab {
    Values,
    Computed,
    Bands,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum VariablesInput {
    SysNamespace,
    SysName,
    SysInit,
    SysMin,
    SysMax,
    SysUnit,
    SysComment,
    SysValue(String, String),
    BandId,
    BandName,
    BandUpper(usize),
    BandText(usize),
    DerivedName,
    DerivedUnit,
    DerivedExpr,
}

#[derive(Clone, Debug)]
pub(super) enum VariablesAction {
    Tab(VariablesTab),
    Close,
    StartInput(VariablesInput),
    CancelInput,
    SysNew,
    SysEdit(String, String),
    SysApply,
    SysCancel,
    SysDelete(String, String),
    SysBandSetMenu,
    SysSetBandSet(String),
    BandNew,
    BandEdit(String),
    BandApply,
    BandCancel,
    BandDelete(String),
    BandConfirmDelete(String),
    BandCancelDelete,
    BandAddRow,
    BandRemoveRow(usize),
    BandOpMenu(usize),
    BandSetInclusive(usize, bool),
    BandColorMenu(usize),
    BandSetColor(usize, Option<u8>),
    DerivedEdit(String),
    DerivedClear,
    DerivedSave,
    DerivedRemove(String),
    DerivedRecompute,
    DerivedInsert(String),
}

#[derive(Clone)]
pub(super) struct SysDraft {
    pub(super) editing: Option<(String, String)>,
    pub(super) namespace: String,
    pub(super) name: String,
    pub(super) init: String,
    pub(super) min: String,
    pub(super) max: String,
    pub(super) unit: String,
    pub(super) comment: String,
    pub(super) band_set_id: String,
}

#[derive(Clone)]
pub(super) struct BandDraft {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) bands: Vec<Band>,
    pub(super) editing: Option<String>,
}

pub(super) struct VariablesModal {
    pub(super) tab: VariablesTab,
    pub(super) sys_draft: Option<SysDraft>,
    pub(super) band_draft: Option<BandDraft>,
    pub(super) derived_name: String,
    pub(super) derived_unit: String,
    pub(super) derived_expression: String,
    pub(super) derived_editing: Option<String>,
    pub(super) derived_error: String,
    pub(super) confirm_delete_band: Option<String>,
    pub(super) input: Option<(VariablesInput, TextInputState)>,
    pub(super) error: String,
    pub(super) scroll: canvat::ScrollState,
    pub(super) ref_scroll: canvat::ScrollState,
}

impl VariablesModal {
    pub(super) fn new(tab: VariablesTab) -> Self {
        Self {
            tab,
            sys_draft: None,
            band_draft: None,
            derived_name: String::new(),
            derived_unit: String::new(),
            derived_expression: String::new(),
            derived_editing: None,
            derived_error: String::new(),
            confirm_delete_band: None,
            input: None,
            error: String::new(),
            scroll: canvat::ScrollState::new(),
            ref_scroll: canvat::ScrollState::new(),
        }
    }
}

fn optional_number(text: &str) -> Result<Option<f64>, ()> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(Some)
        .ok_or(())
}

fn sys_draft_validate(draft: &SysDraft) -> Result<SysVarDef, String> {
    let namespace = draft.namespace.trim().to_string();
    let name = draft.name.trim().to_string();
    if namespace.is_empty() || name.is_empty() {
        return Err("namespace and name must not be empty".into());
    }
    if namespace.contains("::") || name.contains("::") {
        return Err("namespace and name must not contain \"::\"".into());
    }
    let init = draft
        .init
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| "initial value must be a number".to_string())?;
    let min =
        optional_number(&draft.min).map_err(|_| "bounds must be numbers or blank".to_string())?;
    let max =
        optional_number(&draft.max).map_err(|_| "bounds must be numbers or blank".to_string())?;
    if let (Some(lo), Some(hi)) = (min, max)
        && lo > hi
    {
        return Err(format!("lower bound {lo} is greater than upper bound {hi}"));
    }
    Ok(SysVarDef {
        namespace,
        name,
        init,
        min,
        max,
        unit: draft.unit.trim().to_string(),
        comment: draft.comment.trim().to_string(),
        label_sets: Vec::new(),
        band_set_id: if draft.band_set_id.is_empty() {
            None
        } else {
            Some(draft.band_set_id.clone())
        },
        labels: Vec::new(),
    })
}

fn checked_band_set(draft: &BandDraft) -> Result<BandSet, String> {
    let id = draft.id.trim().to_string();
    let name = draft.name.trim().to_string();
    if id.is_empty() || id.chars().count() > 64 {
        return Err("band set id must be 1–64 characters".into());
    }
    if name.is_empty() || name.chars().count() > 40 {
        return Err("band set name must be 1–40 characters".into());
    }
    let mut bands = draft.bands.clone();
    if bands.is_empty() || bands.len() > 64 {
        return Err("band set needs 1–64 bands".into());
    }
    for band in &mut bands {
        if band.upper.is_some_and(|upper| !upper.is_finite()) {
            return Err("band bounds must be finite".into());
        }
        band.text = band.text.trim().to_string();
        if band.text.chars().count() > 80 {
            return Err("band text is limited to 80 characters".into());
        }
        if band.color.is_some_and(|color| color > 63) {
            return Err("band color slot must be 0–63".into());
        }
    }
    bands.sort_by(|a, b| match (a.upper, b.upper) {
        (Some(left), Some(right)) => left
            .total_cmp(&right)
            .then_with(|| a.inclusive.cmp(&b.inclusive)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    if bands.iter().filter(|band| band.upper.is_none()).count() != 1 {
        return Err("band set needs exactly one open-ended final band".into());
    }
    if bands.last().is_some_and(|band| band.upper.is_some()) {
        return Err("the open-ended band must be last".into());
    }
    if bands
        .windows(2)
        .any(|pair| pair[0].upper == pair[1].upper && pair[0].inclusive == pair[1].inclusive)
    {
        return Err("band set needs unique bound/mode pairs".into());
    }
    Ok(BandSet { id, name, bands })
}

#[derive(Clone)]
struct DerivedRef {
    key: String,
    name: String,
    bus: String,
    frame: Option<String>,
    frame_id: Option<String>,
}

fn derived_references(app: &Session) -> Vec<DerivedRef> {
    let catalog = model::build_catalog(app);
    let mut out = Vec::new();
    for channel in &catalog.channels {
        for message in &channel.messages {
            let frame = match channel.kind {
                "can" => Some(message.name.clone()),
                "fr" => Some(format!("slot{}", message.id)),
                _ => Some(message.name.clone()),
            };
            let frame_id = if channel.kind == "can" {
                Some(format!(
                    "0x{:0width$X}",
                    message.id,
                    width = if message.addr.len() > 5 { 8 } else { 3 }
                ))
            } else {
                None
            };
            for signal in &message.signals {
                out.push(DerivedRef {
                    key: signal.key.text(),
                    name: signal.name.clone(),
                    bus: channel.name.clone(),
                    frame: frame.clone(),
                    frame_id: frame_id.clone(),
                });
            }
        }
    }
    for def in &app.derived_defs {
        out.push(DerivedRef {
            key: format!("derived:{}", def.id),
            name: def.name.clone(),
            bus: "derived".into(),
            frame: None,
            frame_id: None,
        });
    }
    out
}

fn resolve_derived(expr: &str, refs: &[DerivedRef]) -> Result<Vec<DerivedSource>, String> {
    let ast = crate::derived::parse(expr)?;
    let mut sources = Vec::new();
    for name in crate::derived::references(&ast) {
        let exact: Vec<&DerivedRef> = refs
            .iter()
            .filter(|signal| {
                signal.name == name
                    || format!("{}:{}", signal.bus, signal.name) == name
                    || signal.frame.as_ref().is_some_and(|frame| {
                        format!("{}:{frame}:{}", signal.bus, signal.name) == name
                    })
                    || signal.frame_id.as_ref().is_some_and(|frame| {
                        format!("{}:{frame}:{}", signal.bus, signal.name) == name
                    })
                    || signal.key == name
            })
            .collect();
        if exact.is_empty() {
            return Err(format!("unknown signal [{name}]"));
        }
        if exact.len() > 1 {
            return Err(format!("[{name}] is ambiguous; use [Bus:Message:Signal]"));
        }
        sources.push(DerivedSource {
            name: name.to_string(),
            key: exact[0].key.clone(),
        });
    }
    Ok(sources)
}

fn insert_token(reference: &DerivedRef, refs: &[DerivedRef]) -> String {
    if reference.bus == "derived" {
        let count = refs
            .iter()
            .filter(|candidate| candidate.bus == "derived" && candidate.name == reference.name)
            .count();
        if count <= 1 {
            return format!("derived:{}", reference.name);
        }
        return reference.key.clone();
    }
    if let Some(frame) = &reference.frame {
        let same = refs
            .iter()
            .filter(|candidate| {
                candidate.bus == reference.bus
                    && candidate.name == reference.name
                    && candidate.frame.as_deref() == Some(frame.as_str())
            })
            .count();
        let token = if same > 1 {
            reference.frame_id.as_deref().unwrap_or(frame.as_str())
        } else {
            frame.as_str()
        };
        return format!("{}:{token}:{}", reference.bus, reference.name);
    }
    format!("{}:{}", reference.bus, reference.name)
}

impl NativeApp {
    pub(super) fn handle_variables_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        let confirm = matches!(
            &self.ui.modal,
            Some(Modal::Variables(state)) if state.confirm_delete_band.is_some()
        );
        if confirm {
            match ev.key {
                Key::Esc => self.execute_variables_action(VariablesAction::BandCancelDelete),
                Key::Enter => {
                    if let Some(Modal::Variables(state)) = self.ui.modal.as_ref()
                        && let Some(id) = state.confirm_delete_band.clone()
                    {
                        self.execute_variables_action(VariablesAction::BandConfirmDelete(id));
                    }
                }
                _ => {}
            }
            return;
        }
        let editing =
            matches!(&self.ui.modal, Some(Modal::Variables(state)) if state.input.is_some());
        if editing {
            match ev.key {
                Key::Esc => {
                    self.execute_variables_action(VariablesAction::CancelInput);
                    return;
                }
                Key::Enter => {
                    let _ = self.commit_variables_input();
                    return;
                }
                _ => {}
            }
            if let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
                && let Some((_, input)) = state.input.as_mut()
            {
                input.handle_key(ev, ticks);
            }
            return;
        }
        match ev.key {
            Key::Esc => self.execute_variables_action(VariablesAction::Close),
            Key::Up => self.variables_scroll(-1),
            Key::Down => self.variables_scroll(1),
            _ => {}
        }
    }

    fn variables_scroll(&mut self, delta: i64) {
        if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
            match state.tab {
                VariablesTab::Computed => {
                    state.ref_scroll.scroll_by(delta as i32);
                }
                VariablesTab::Values | VariablesTab::Bands => {
                    state.scroll.scroll_by(delta as i32);
                }
            }
        }
    }

    fn have_variables_input(&self, key: &VariablesInput) -> bool {
        matches!(
            &self.ui.modal,
            Some(Modal::Variables(state)) if state.input.as_ref().is_some_and(|(active, _)| active == key)
        )
    }

    fn start_variables_input(&mut self, key: VariablesInput) {
        if self.have_variables_input(&key) {
            return;
        }
        if !self.commit_variables_input() {
            return;
        }
        let value = {
            let Some(Modal::Variables(state)) = self.ui.modal.as_ref() else {
                return;
            };
            match &key {
                VariablesInput::SysNamespace => {
                    state.sys_draft.as_ref().map(|d| d.namespace.clone())
                }
                VariablesInput::SysName => state.sys_draft.as_ref().map(|d| d.name.clone()),
                VariablesInput::SysInit => state.sys_draft.as_ref().map(|d| d.init.clone()),
                VariablesInput::SysMin => state.sys_draft.as_ref().map(|d| d.min.clone()),
                VariablesInput::SysMax => state.sys_draft.as_ref().map(|d| d.max.clone()),
                VariablesInput::SysUnit => state.sys_draft.as_ref().map(|d| d.unit.clone()),
                VariablesInput::SysComment => state.sys_draft.as_ref().map(|d| d.comment.clone()),
                VariablesInput::SysValue(namespace, name) => self
                    .session
                    .snap
                    .sysvars
                    .iter()
                    .find(|view| view.def.namespace == *namespace && view.def.name == *name)
                    .map(|view| super::app::fmt_num(view.value)),
                VariablesInput::BandId => state.band_draft.as_ref().map(|d| d.id.clone()),
                VariablesInput::BandName => state.band_draft.as_ref().map(|d| d.name.clone()),
                VariablesInput::BandUpper(index) => state.band_draft.as_ref().and_then(|d| {
                    d.bands
                        .get(*index)
                        .map(|band| band.upper.map(super::app::fmt_num).unwrap_or_default())
                }),
                VariablesInput::BandText(index) => state
                    .band_draft
                    .as_ref()
                    .and_then(|d| d.bands.get(*index).map(|band| band.text.clone())),
                VariablesInput::DerivedName => Some(state.derived_name.clone()),
                VariablesInput::DerivedUnit => Some(state.derived_unit.clone()),
                VariablesInput::DerivedExpr => Some(state.derived_expression.clone()),
            }
        };
        let Some(value) = value else {
            return;
        };
        if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
            state.input = Some((key, TextInputState::with_text(value)));
            state.error.clear();
        }
    }

    pub(super) fn commit_variables_input(&mut self) -> bool {
        let Some((key, text)) = (match &self.ui.modal {
            Some(Modal::Variables(state)) => state
                .input
                .as_ref()
                .map(|(key, input)| (key.clone(), input.text().to_string())),
            _ => None,
        }) else {
            return true;
        };
        if let VariablesInput::SysValue(namespace, name) = &key {
            match text.trim().parse::<f64>() {
                Ok(value) if value.is_finite() => {
                    self.session.send(BusCommand::SetSysVar {
                        namespace: namespace.clone(),
                        name: name.clone(),
                        value,
                    });
                    if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                        state.input = None;
                        state.error.clear();
                    }
                    return true;
                }
                _ => {
                    if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                        state.error = "value must be a number".into();
                    }
                    return false;
                }
            }
        }
        if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
            match key {
                VariablesInput::SysNamespace => {
                    if let Some(draft) = state.sys_draft.as_mut() {
                        draft.namespace = text;
                    }
                }
                VariablesInput::SysName => {
                    if let Some(draft) = state.sys_draft.as_mut() {
                        draft.name = text;
                    }
                }
                VariablesInput::SysInit => {
                    if let Some(draft) = state.sys_draft.as_mut() {
                        draft.init = text;
                    }
                }
                VariablesInput::SysMin => {
                    if let Some(draft) = state.sys_draft.as_mut() {
                        draft.min = text;
                    }
                }
                VariablesInput::SysMax => {
                    if let Some(draft) = state.sys_draft.as_mut() {
                        draft.max = text;
                    }
                }
                VariablesInput::SysUnit => {
                    if let Some(draft) = state.sys_draft.as_mut() {
                        draft.unit = text;
                    }
                }
                VariablesInput::SysComment => {
                    if let Some(draft) = state.sys_draft.as_mut() {
                        draft.comment = text;
                    }
                }
                VariablesInput::SysValue(_, _) => {}
                VariablesInput::BandId => {
                    if let Some(draft) = state.band_draft.as_mut()
                        && draft.editing.is_none()
                    {
                        draft.id = text;
                    }
                }
                VariablesInput::BandName => {
                    if let Some(draft) = state.band_draft.as_mut() {
                        draft.name = text;
                    }
                }
                VariablesInput::BandUpper(index) => {
                    if let Some(draft) = state.band_draft.as_mut()
                        && let Some(band) = draft.bands.get_mut(index)
                    {
                        match optional_number(&text) {
                            Ok(upper) => band.upper = upper,
                            Err(()) => {
                                state.error = "band bound must be a number or blank".into();
                                return false;
                            }
                        }
                    }
                }
                VariablesInput::BandText(index) => {
                    if let Some(draft) = state.band_draft.as_mut()
                        && let Some(band) = draft.bands.get_mut(index)
                    {
                        band.text = text;
                    }
                }
                VariablesInput::DerivedName => state.derived_name = text,
                VariablesInput::DerivedUnit => state.derived_unit = text,
                VariablesInput::DerivedExpr => state.derived_expression = text,
            }
            state.input = None;
            state.error.clear();
        }
        true
    }

    pub(super) fn execute_variables_action(&mut self, action: VariablesAction) {
        if matches!(action, VariablesAction::Close) {
            self.ui.modal = None;
            return;
        }
        if matches!(action, VariablesAction::CancelInput) {
            if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                state.input = None;
                state.error.clear();
            }
            return;
        }
        if matches!(action, VariablesAction::BandCancelDelete) {
            if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                state.confirm_delete_band = None;
                state.error.clear();
            }
            return;
        }
        if matches!(action, VariablesAction::BandConfirmDelete(_))
            && let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
        {
            state.confirm_delete_band = None;
        }
        if let VariablesAction::StartInput(key) = &action {
            self.start_variables_input(key.clone());
            self.position_started_text_input();
            return;
        }
        if !self.commit_variables_input() {
            return;
        }
        match action {
            VariablesAction::Tab(tab) => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.tab = tab;
                    state.scroll = canvat::ScrollState::new();
                    state.ref_scroll = canvat::ScrollState::new();
                    state.error.clear();
                }
            }
            VariablesAction::SysNew => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.sys_draft = Some(SysDraft {
                        editing: None,
                        namespace: "SysVar".into(),
                        name: String::new(),
                        init: "0".into(),
                        min: String::new(),
                        max: String::new(),
                        unit: String::new(),
                        comment: String::new(),
                        band_set_id: String::new(),
                    });
                    state.error.clear();
                }
            }
            VariablesAction::SysEdit(namespace, name) => {
                let existing = self
                    .session
                    .snap
                    .sysvars
                    .iter()
                    .find(|view| view.def.namespace == namespace && view.def.name == name)
                    .map(|view| view.def.clone());
                let Some(def) = existing else {
                    return;
                };
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.sys_draft = Some(SysDraft {
                        editing: Some((def.namespace.clone(), def.name.clone())),
                        namespace: def.namespace,
                        name: def.name,
                        init: super::app::fmt_num(def.init),
                        min: def.min.map(super::app::fmt_num).unwrap_or_default(),
                        max: def.max.map(super::app::fmt_num).unwrap_or_default(),
                        unit: def.unit,
                        comment: def.comment,
                        band_set_id: def.band_set_id.unwrap_or_default(),
                    });
                    state.error.clear();
                }
            }
            VariablesAction::SysApply => {
                let draft = match &self.ui.modal {
                    Some(Modal::Variables(state)) => state.sys_draft.clone(),
                    _ => None,
                };
                let Some(draft) = draft else {
                    return;
                };
                match sys_draft_validate(&draft) {
                    Ok(mut def) => {
                        if let Some((old_ns, old_name)) = &draft.editing
                            && (old_ns != &def.namespace || old_name != &def.name)
                        {
                            self.session.send(BusCommand::DeleteSysVar {
                                namespace: old_ns.clone(),
                                name: old_name.clone(),
                            });
                        }
                        if let Some((old_ns, old_name)) = &draft.editing
                            && let Some(old) = self.session.snap.sysvars.iter().find(|view| {
                                view.def.namespace == *old_ns && view.def.name == *old_name
                            })
                        {
                            def.label_sets = old.def.label_sets.clone();
                        }
                        self.session.send(BusCommand::DefineSysVar(def));
                        if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                            state.sys_draft = None;
                            state.error.clear();
                        }
                    }
                    Err(error) => {
                        if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                            state.error = error;
                        }
                    }
                }
            }
            VariablesAction::SysCancel => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.sys_draft = None;
                    state.error.clear();
                }
            }
            VariablesAction::SysDelete(namespace, name) => {
                self.session
                    .send(BusCommand::DeleteSysVar { namespace, name });
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            VariablesAction::SysBandSetMenu => {
                let current = match &self.ui.modal {
                    Some(Modal::Variables(state)) => state
                        .sys_draft
                        .as_ref()
                        .map(|draft| draft.band_set_id.clone()),
                    _ => None,
                };
                let Some(current) = current else {
                    return;
                };
                let mut options = vec![(
                    "none".to_string(),
                    current.is_empty(),
                    MenuAction::VariablesCmd(VariablesAction::SysSetBandSet(String::new())),
                )];
                for set in self.session.band_sets.clone() {
                    let active = set.id == current;
                    let id = set.id.clone();
                    options.push((
                        set.name,
                        active,
                        MenuAction::VariablesCmd(VariablesAction::SysSetBandSet(id)),
                    ));
                }
                self.open_dropdown(options);
            }
            VariablesAction::SysSetBandSet(id) => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.sys_draft.as_mut()
                {
                    draft.band_set_id = id;
                }
            }
            VariablesAction::BandNew => {
                let existing = self.session.band_sets.clone();
                let mut n = existing.len() + 1;
                while existing.iter().any(|set| set.id == format!("bands{n}")) {
                    n += 1;
                }
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.band_draft = Some(BandDraft {
                        id: format!("bands{n}"),
                        name: format!("Bands {n}"),
                        bands: vec![Band {
                            upper: None,
                            inclusive: false,
                            text: "all".into(),
                            color: None,
                        }],
                        editing: None,
                    });
                    state.error.clear();
                }
            }
            VariablesAction::BandEdit(id) => {
                let existing = self
                    .session
                    .band_sets
                    .iter()
                    .find(|set| set.id == id)
                    .cloned();
                let Some(set) = existing else {
                    return;
                };
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.band_draft = Some(BandDraft {
                        id: set.id.clone(),
                        name: set.name,
                        bands: set.bands,
                        editing: Some(set.id),
                    });
                    state.error.clear();
                }
            }
            VariablesAction::BandApply => {
                let draft = match &self.ui.modal {
                    Some(Modal::Variables(state)) => state.band_draft.clone(),
                    _ => None,
                };
                let Some(draft) = draft else {
                    return;
                };
                match checked_band_set(&draft) {
                    Ok(set) => {
                        if let Some(old) = &draft.editing
                            && old != &set.id
                        {
                            self.session.band_sets.retain(|entry| entry.id != *old);
                        }
                        self.session.band_sets.retain(|entry| entry.id != set.id);
                        for rule in self
                            .session
                            .state_trackers
                            .iter_mut()
                            .flat_map(|window| window.rules.values_mut())
                        {
                            if rule.band_set_id.as_deref() == Some(set.id.as_str()) {
                                rule.bands = set.bands.clone();
                            }
                        }
                        for def in &mut self.session.derived_defs {
                            if def.band_set_id.as_deref() == Some(set.id.as_str()) {
                                def.bands = set.bands.clone();
                            }
                        }
                        self.session.band_sets.push(set);
                        if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                            state.band_draft = None;
                            state.error.clear();
                        }
                    }
                    Err(error) => {
                        if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                            state.error = error;
                        }
                    }
                }
            }
            VariablesAction::BandCancel => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.band_draft = None;
                    state.error.clear();
                }
            }
            VariablesAction::BandDelete(id) => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.confirm_delete_band = Some(id);
                    state.error.clear();
                }
            }
            VariablesAction::BandConfirmDelete(id) => {
                let unbound: Vec<(String, String)> = self
                    .session
                    .snap
                    .sysvars
                    .iter()
                    .filter(|view| view.def.band_set_id.as_deref() == Some(id.as_str()))
                    .map(|view| (view.def.namespace.clone(), view.def.name.clone()))
                    .collect();
                for (namespace, name) in unbound {
                    self.session.send(BusCommand::SetSysVarBandSet {
                        namespace,
                        name,
                        band_set_id: None,
                    });
                }
                self.session.band_sets.retain(|set| set.id != id);
                for window in &mut self.session.values_windows {
                    for row in &mut window.rows {
                        if row.band_set_id.as_deref() == Some(id.as_str()) {
                            row.band_set_id = None;
                            row.bands.clear();
                        }
                    }
                }
                for window in &mut self.session.state_trackers {
                    for rule in window.rules.values_mut() {
                        if rule.band_set_id.as_deref() == Some(id.as_str()) {
                            rule.band_set_id = None;
                            rule.bands.clear();
                        }
                    }
                }
                for def in &mut self.session.derived_defs {
                    if def.band_set_id.as_deref() == Some(id.as_str()) {
                        def.band_set_id = None;
                        def.bands.clear();
                    }
                }
                for page in &mut self.ui.panel_book.pages {
                    for widget in &mut page.widgets {
                        if widget.get("bandSet").and_then(|v| v.as_str()) == Some(id.as_str()) {
                            widget.remove("bandSet");
                        }
                        if widget.get("levelSet").and_then(|v| v.as_str()) == Some(id.as_str()) {
                            widget.remove("levelSet");
                        }
                    }
                }
                super::panel::save_panel_book(&mut self.session, &self.ui);
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.confirm_delete_band = None;
                    if state
                        .band_draft
                        .as_ref()
                        .is_some_and(|draft| draft.editing.as_deref() == Some(id.as_str()))
                    {
                        state.band_draft = None;
                    }
                    state.error.clear();
                }
            }
            VariablesAction::BandAddRow => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.band_draft.as_mut()
                {
                    if draft.bands.len() >= 64 {
                        state.error = "at most 64 bands are allowed".into();
                    } else {
                        draft.bands.push(Band {
                            upper: Some(0.0),
                            inclusive: false,
                            text: String::new(),
                            color: None,
                        });
                    }
                }
            }
            VariablesAction::BandRemoveRow(index) => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.band_draft.as_mut()
                    && index < draft.bands.len()
                {
                    if draft.bands.len() <= 1 {
                        state.error = "add at least one band".into();
                    } else {
                        draft.bands.remove(index);
                    }
                }
            }
            VariablesAction::BandOpMenu(index) => {
                let current = match &self.ui.modal {
                    Some(Modal::Variables(state)) => state
                        .band_draft
                        .as_ref()
                        .and_then(|draft| draft.bands.get(index))
                        .map(|band| band.inclusive),
                    _ => None,
                };
                let Some(current) = current else {
                    return;
                };
                self.open_dropdown(vec![
                    (
                        "<".to_string(),
                        !current,
                        MenuAction::VariablesCmd(VariablesAction::BandSetInclusive(index, false)),
                    ),
                    (
                        "≤".to_string(),
                        current,
                        MenuAction::VariablesCmd(VariablesAction::BandSetInclusive(index, true)),
                    ),
                ]);
            }
            VariablesAction::BandSetInclusive(index, inclusive) => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.band_draft.as_mut()
                    && let Some(band) = draft.bands.get_mut(index)
                {
                    band.inclusive = inclusive;
                }
            }
            VariablesAction::BandColorMenu(index) => {
                let current = match &self.ui.modal {
                    Some(Modal::Variables(state)) => state
                        .band_draft
                        .as_ref()
                        .and_then(|draft| draft.bands.get(index))
                        .map(|band| band.color),
                    _ => None,
                };
                let Some(current) = current else {
                    return;
                };
                let mut options = vec![(
                    "None".to_string(),
                    current.is_none(),
                    MenuAction::VariablesCmd(VariablesAction::BandSetColor(index, None)),
                )];
                for color in 0u8..8 {
                    options.push((
                        super::theme::color_slot_name(color).to_string(),
                        current == Some(color),
                        MenuAction::VariablesCmd(VariablesAction::BandSetColor(index, Some(color))),
                    ));
                }
                self.open_dropdown(options);
            }
            VariablesAction::BandSetColor(index, color) => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
                    && let Some(draft) = state.band_draft.as_mut()
                    && let Some(band) = draft.bands.get_mut(index)
                {
                    band.color = color;
                }
            }
            VariablesAction::DerivedEdit(id) => {
                let existing = self
                    .session
                    .derived_defs
                    .iter()
                    .find(|def| def.id == id)
                    .cloned();
                let Some(def) = existing else {
                    return;
                };
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.derived_editing = Some(def.id);
                    state.derived_name = def.name;
                    state.derived_unit = def.unit;
                    state.derived_expression = def.expression;
                    state.derived_error.clear();
                    state.error.clear();
                }
            }
            VariablesAction::DerivedClear => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.derived_editing = None;
                    state.derived_name.clear();
                    state.derived_unit.clear();
                    state.derived_expression.clear();
                    state.derived_error.clear();
                    state.error.clear();
                }
            }
            VariablesAction::DerivedSave => {
                let (editing, name, unit, expression) = match &self.ui.modal {
                    Some(Modal::Variables(state)) => (
                        state.derived_editing.clone(),
                        state.derived_name.trim().to_string(),
                        state.derived_unit.trim().to_string(),
                        state.derived_expression.trim().to_string(),
                    ),
                    _ => return,
                };
                if name.is_empty() || expression.is_empty() {
                    if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                        state.derived_error = "name and expression are required".into();
                    }
                    return;
                }
                let refs = derived_references(&self.session);
                let sources = match resolve_derived(&expression, &refs) {
                    Ok(sources) => sources,
                    Err(error) => {
                        if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                            state.derived_error = error;
                        }
                        return;
                    }
                };
                let mut defs = self.session.derived_defs.clone();
                if let Some(id) = &editing {
                    if let Some(def) = defs.iter_mut().find(|def| &def.id == id) {
                        def.name = name;
                        def.unit = unit;
                        def.expression = expression;
                        def.sources = sources;
                    }
                } else {
                    let mut counter = defs.len() + 1;
                    while defs.iter().any(|def| def.id == format!("derived{counter}")) {
                        counter += 1;
                    }
                    defs.push(DerivedDef {
                        id: format!("derived{counter}"),
                        name,
                        unit,
                        expression,
                        band_set_id: None,
                        bands: Vec::new(),
                        cuts: Vec::new(),
                        names: Vec::new(),
                        sources,
                    });
                }
                let count = defs.len();
                self.session.set_derived_defs(defs);
                self.session.status = if count == 1 {
                    "1 derived channel".into()
                } else {
                    format!("{count} derived channels")
                };
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    state.derived_editing = None;
                    state.derived_name.clear();
                    state.derived_unit.clear();
                    state.derived_expression.clear();
                    state.derived_error.clear();
                    state.error.clear();
                }
            }
            VariablesAction::DerivedRemove(id) => {
                let defs: Vec<DerivedDef> = self
                    .session
                    .derived_defs
                    .iter()
                    .filter(|def| def.id != id)
                    .cloned()
                    .collect();
                let count = defs.len();
                self.session.set_derived_defs(defs);
                self.session.status = if count == 1 {
                    "1 derived channel".into()
                } else {
                    format!("{count} derived channels")
                };
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    if state.derived_editing.as_deref() == Some(id.as_str()) {
                        state.derived_editing = None;
                        state.derived_name.clear();
                        state.derived_unit.clear();
                        state.derived_expression.clear();
                    }
                    state.error.clear();
                }
            }
            VariablesAction::DerivedRecompute => {
                let count = self.session.derived_defs.len();
                self.session.recompute_derived();
                self.session.status = if count == 1 {
                    "1 computed channel recomputed".into()
                } else {
                    format!("{count} computed channels recomputed")
                };
            }
            VariablesAction::DerivedInsert(token) => {
                if let Some(Modal::Variables(state)) = self.ui.modal.as_mut() {
                    if !state.derived_expression.trim().is_empty() {
                        state.derived_expression.push(' ');
                    }
                    state.derived_expression.push('[');
                    state.derived_expression.push_str(&token);
                    state.derived_expression.push(']');
                    state.derived_error.clear();
                }
            }
            VariablesAction::Close
            | VariablesAction::StartInput(_)
            | VariablesAction::CancelInput
            | VariablesAction::BandCancelDelete => {}
        }
    }

    pub(super) fn handle_variables_mouse(&mut self, m: MouseEvent) {
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
            if let Some(list) = self.ui.modal_list
                && let Some(Modal::Variables(state)) = self.ui.modal.as_mut()
            {
                match state.tab {
                    VariablesTab::Computed => {
                        state.ref_scroll.handle_mouse(list, m);
                    }
                    VariablesTab::Values | VariablesTab::Bands => {
                        state.scroll.handle_mouse(list, m);
                    }
                }
            }
            return;
        }
        if let MouseKind::Down(button) = m.kind
            && button == MouseButton::Left
        {
            let hit = self.take_modal_hit(m);
            let confirm = matches!(
                &self.ui.modal,
                Some(Modal::Variables(state)) if state.confirm_delete_band.is_some()
            );
            if confirm {
                match hit {
                    Some(Hit::Variables(VariablesAction::BandConfirmDelete(id))) => {
                        self.execute_variables_action(VariablesAction::BandConfirmDelete(id));
                    }
                    Some(Hit::Variables(VariablesAction::BandCancelDelete)) => {
                        self.execute_variables_action(VariablesAction::BandCancelDelete);
                    }
                    _ => {}
                }
                return;
            }
            match hit {
                Some(Hit::Variables(action)) => self.execute_variables_action(action),
                None => {
                    let _ = self.commit_variables_input();
                }
                _ => {}
            }
        }
    }
}

fn draw_var_button(
    hits: &mut Vec<(Rect, Hit)>,
    view: &mut View<'_>,
    rect: Rect,
    label: &str,
    style: Style,
    action: VariablesAction,
) {
    if rect.is_empty() {
        return;
    }
    super::theme::render_button(view, rect, label, style, true);
    hits.push((rect, Hit::Variables(action)));
}

#[allow(clippy::too_many_arguments)]
fn draw_var_field(
    view: &mut View<'_>,
    rect: Rect,
    state: &mut VariablesModal,
    key: VariablesInput,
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
        hits.push((rect, Hit::Variables(VariablesAction::StartInput(key))));
        return;
    }
    view.fill_bg(rect, p.input);
    view.print(
        rect.x,
        rect.y,
        &TableState::clip_text(&format!(" {display}"), rect.w),
        Style::new()
            .fg(if placeholder { p.dim } else { p.text })
            .bg(p.input),
    );
    hits.push((rect, Hit::Variables(VariablesAction::StartInput(key))));
}

pub(super) fn draw_variables_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let width = view.width().saturating_sub(4).clamp(72, 124);
    let height = view.height().saturating_sub(2).clamp(18, 38);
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
    let bold = Style::new().fg(p.strong).bold();
    let title = format!(
        " Variables  ·  {} values · {} computed ",
        app.snap.sysvars.len(),
        app.derived_defs.len()
    );
    view.print(
        rect.x + 1,
        rect.y,
        &title,
        role_style(p, Role::ModalVariables),
    );
    let close_x = rect.right().saturating_sub(8);
    draw_var_button(
        &mut ui.hits,
        view,
        Rect::new(close_x, rect.y, 7, 1),
        "Esc",
        btn,
        VariablesAction::Close,
    );

    let hits = {
        let Some(Modal::Variables(state)) = ui.modal.as_mut() else {
            return;
        };
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        let tabs = [
            ("System variables", VariablesTab::Values),
            ("Computed channels", VariablesTab::Computed),
            ("Band sets", VariablesTab::Bands),
        ];
        let mut tx = rect.x + 1;
        let tab_y = rect.y + 1;
        for (label, tab) in tabs {
            let active = state.tab == tab;
            let w = (text_width(label) + 2) as u16;
            if active {
                view.fill_bg(Rect::new(tx, tab_y, w, 1), p.panel_alt);
            }
            view.print(
                tx + 1,
                tab_y,
                label,
                if active {
                    Style::new().fg(p.accent).bold()
                } else {
                    st(p.muted)
                },
            );
            hits.push((
                Rect::new(tx, tab_y, w, 1),
                Hit::Variables(VariablesAction::Tab(tab)),
            ));
            tx += w + 1;
        }
        view.hline(
            rect.x + 1,
            tab_y + 1,
            rect.w.saturating_sub(2),
            Line::thin(p.border_soft),
        );
        let footer_y = rect.bottom().saturating_sub(1);
        form::footer_rule(view, rect, footer_y.saturating_sub(1), p);
        let body = Rect::new(
            rect.x + 2,
            tab_y + 2,
            rect.w.saturating_sub(4),
            rect.bottom().saturating_sub(tab_y + 4),
        );
        ui.modal_list = Some(body);
        match state.tab {
            VariablesTab::Values => draw_values_tab(app, state, view, body, p, ticks, &mut hits),
            VariablesTab::Computed => {
                draw_computed_tab(app, state, view, body, p, ticks, &mut hits)
            }
            VariablesTab::Bands => draw_bands_tab(app, state, view, body, p, ticks, &mut hits),
        }
        if let Some(id) = state.confirm_delete_band.clone() {
            let box_w = 44.min(rect.w.saturating_sub(6));
            let box_rect = Rect::new(
                rect.x + rect.w.saturating_sub(box_w) / 2,
                rect.y + rect.h.saturating_sub(6) / 2,
                box_w,
                6,
            );
            view.cover(box_rect, Style::new().fg(p.text).bg(p.panel));
            view.outline(box_rect, Line::thin(p.error));
            view.print(box_rect.x + 1, box_rect.y, " Delete band set? ", bold);
            view.print(
                box_rect.x + 2,
                box_rect.y + 2,
                &TableState::clip_text(
                    &format!("Delete band set {id}? This cannot be undone."),
                    box_rect.w.saturating_sub(4),
                ),
                st(p.muted),
            );
            let y = box_rect.y + box_rect.h.saturating_sub(2);
            draw_var_button(
                &mut hits,
                view,
                Rect::new(box_rect.x + box_rect.w.saturating_sub(21), y, 10, 1),
                "Delete",
                Style::new().fg(p.background).bg(p.error).bold(),
                VariablesAction::BandConfirmDelete(id),
            );
            draw_var_button(
                &mut hits,
                view,
                Rect::new(box_rect.x + box_rect.w.saturating_sub(10), y, 8, 1),
                "Cancel",
                btn,
                VariablesAction::BandCancelDelete,
            );
        }
        if !state.error.is_empty() {
            form::footer_text(
                view,
                rect,
                footer_y,
                &format!("error: {}", state.error),
                form::footer_error_style(p),
                p,
            );
        }
        hits
    };
    ui.hits.extend(hits);
}

fn draw_values_tab(
    app: &Session,
    state: &mut VariablesModal,
    view: &mut View<'_>,
    body: Rect,
    p: &Palette,
    ticks: u64,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let danger = Style::new().fg(p.error).bg(p.button);
    let bold = Style::new().fg(p.strong).bold();
    let mut y = body.y;
    draw_var_button(
        hits,
        view,
        Rect::new(body.x, y, 11, 1),
        "+ Variable",
        primary,
        VariablesAction::SysNew,
    );
    view.print(
        body.x + 13,
        y,
        &TableState::clip_text(
            "Values reset to Init on start · scripts: sys_get(\"ns::name\"), sys_set(\"ns::name\", value)",
            body.w.saturating_sub(14),
        ),
        st(p.muted),
    );
    y += 2;
    if let Some(draft) = state.sys_draft.clone() {
        let panel = Rect::new(body.x, y, body.w, 4);
        view.fill_bg(panel, p.panel_alt);
        view.print(
            body.x,
            y,
            &format!(
                " {} variable",
                if draft.editing.is_some() {
                    "Edit"
                } else {
                    "New"
                }
            ),
            bold,
        );
        let mut draw_fields = |row: u16,
                               fields: &[(&str, VariablesInput, &str, bool, u16)],
                               state: &mut VariablesModal,
                               hits: &mut Vec<(Rect, Hit)>| {
            let label_w = form::label_column_width(fields.iter().map(|field| field.0));
            let mut x = body.x;
            for &(label, ref key, value, placeholder, width) in fields {
                view.print(x, y + row, label, st(p.muted));
                let rect = Rect::new(x + label_w, y + row, width, 1);
                draw_var_field(
                    view,
                    rect,
                    state,
                    key.clone(),
                    if value.is_empty() { label } else { value },
                    placeholder && value.is_empty(),
                    p,
                    ticks,
                    hits,
                );
                x += label_w + width + 2;
            }
        };
        draw_fields(
            1,
            &[
                (
                    "NS",
                    VariablesInput::SysNamespace,
                    &draft.namespace,
                    false,
                    10,
                ),
                ("Name", VariablesInput::SysName, &draft.name, true, 14),
                ("Init", VariablesInput::SysInit, &draft.init, false, 7),
                ("Unit", VariablesInput::SysUnit, &draft.unit, true, 7),
            ],
            state,
            hits,
        );
        draw_fields(
            2,
            &[
                ("Min", VariablesInput::SysMin, &draft.min, true, 7),
                ("Max", VariablesInput::SysMax, &draft.max, true, 7),
            ],
            state,
            hits,
        );
        let band_label = if draft.band_set_id.is_empty() {
            "none".to_string()
        } else {
            app.band_sets
                .iter()
                .find(|set| set.id == draft.band_set_id)
                .map(|set| set.name.clone())
                .unwrap_or_else(|| draft.band_set_id.clone())
        };
        let band_x = body.x + 27;
        view.print(band_x, y + 2, "Band set", st(p.muted));
        let band_w = 18u16;
        draw_var_button(
            hits,
            view,
            Rect::new(band_x + 9, y + 2, band_w, 1),
            &format!("{band_label} ▾"),
            btn,
            VariablesAction::SysBandSetMenu,
        );
        let comment_x = band_x + 9 + band_w + 2;
        if comment_x + 10 < body.right().saturating_sub(18) {
            let comment_w = body.right().saturating_sub(comment_x + 18);
            view.print(comment_x, y + 2, "Note", st(p.muted));
            draw_var_field(
                view,
                Rect::new(comment_x + 5, y + 2, comment_w.saturating_sub(6), 1),
                state,
                VariablesInput::SysComment,
                if draft.comment.is_empty() {
                    "comment"
                } else {
                    &draft.comment
                },
                draft.comment.is_empty(),
                p,
                ticks,
                hits,
            );
        }
        let error = sys_draft_validate(&draft).err();
        view.print(
            body.x,
            y + 3,
            &TableState::clip_text(
                error
                    .as_deref()
                    .unwrap_or("Namespace::Name defines the script key."),
                body.w.saturating_sub(20),
            ),
            if error.is_some() {
                Style::new().fg(p.error)
            } else {
                st(p.dim)
            },
        );
        let apply_x = body.right().saturating_sub(16);
        draw_var_button(
            hits,
            view,
            Rect::new(apply_x, y + 3, 7, 1),
            "Apply",
            primary,
            VariablesAction::SysApply,
        );
        draw_var_button(
            hits,
            view,
            Rect::new(apply_x + 8, y + 3, 8, 1),
            "Cancel",
            btn,
            VariablesAction::SysCancel,
        );
        y += 5;
    }
    let list = Rect::new(body.x, y, body.w, body.bottom().saturating_sub(y));
    let vars = &app.snap.sysvars;
    let viewport = list.h.saturating_sub(1) as usize;
    state.scroll.set_len(vars.len());
    state.scroll.set_viewport(viewport as u16);
    if !vars.is_empty() {
        view.print(list.x, list.y, "Variable", st(p.muted));
        view.print(list.x + 22, list.y, "Value", st(p.muted));
        view.print(list.x + 34, list.y, "Range", st(p.muted));
        view.print(list.x + 52, list.y, "Unit / comment", st(p.muted));
        let offset = state.scroll.offset();
        let rows_y = list.y + 1;
        for (row, var) in vars.iter().enumerate().skip(offset).take(viewport) {
            let ry = rows_y + (row - offset) as u16;
            if ry >= list.bottom() {
                break;
            }
            let key = format!("{}::{}", var.def.namespace, var.def.name);
            view.print(
                list.x,
                ry,
                &TableState::clip_text(&format!("{}  [{}]", var.def.name, var.def.namespace), 21),
                bold,
            );
            let value_rect = Rect::new(list.x + 22, ry, 10, 1);
            let value_text = super::app::fmt_num(var.value);
            draw_var_field(
                view,
                value_rect,
                state,
                VariablesInput::SysValue(var.def.namespace.clone(), var.def.name.clone()),
                &value_text,
                false,
                p,
                ticks,
                hits,
            );
            let range = match (var.def.min, var.def.max) {
                (None, None) => "unbounded".to_string(),
                (lo, hi) => format!(
                    "{} .. {}",
                    lo.map(super::app::fmt_num).unwrap_or_else(|| "-".into()),
                    hi.map(super::app::fmt_num).unwrap_or_else(|| "+".into())
                ),
            };
            view.print(
                list.x + 34,
                ry,
                &TableState::clip_text(&range, 17),
                st(p.muted),
            );
            let meta = format!("{} {}", var.def.unit, var.def.comment);
            view.print(
                list.x + 52,
                ry,
                &TableState::clip_text(meta.trim(), list.w.saturating_sub(67)),
                st(p.muted),
            );
            let actions_x = list.right().saturating_sub(8);
            view.print(actions_x, ry, "edit", Style::new().fg(p.accent).bold());
            hits.push((
                Rect::new(actions_x, ry, 4, 1),
                Hit::Variables(VariablesAction::SysEdit(
                    var.def.namespace.clone(),
                    var.def.name.clone(),
                )),
            ));
            view.print(actions_x + 5, ry, "×", Style::new().fg(p.error).bold());
            hits.push((
                Rect::new(actions_x + 5, ry, 1, 1),
                Hit::Variables(VariablesAction::SysDelete(
                    var.def.namespace.clone(),
                    var.def.name.clone(),
                )),
            ));
            let _ = (key, danger);
        }
    } else {
        view.print(list.x, list.y + 1, "No system variables.", st(p.dim));
        view.print(
            list.x,
            list.y + 2,
            "Use + Variable to define one; scripts read them with sys_get(\"ns::name\").",
            st(p.dim),
        );
    }
}

fn draw_bands_tab(
    app: &Session,
    state: &mut VariablesModal,
    view: &mut View<'_>,
    body: Rect,
    p: &Palette,
    ticks: u64,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let danger = Style::new().fg(p.error).bg(p.button);
    let bold = Style::new().fg(p.strong).bold();
    let mut y = body.y;
    draw_var_button(
        hits,
        view,
        Rect::new(body.x, y, 11, 1),
        "+ Band set",
        primary,
        VariablesAction::BandNew,
    );
    view.print(
        body.x + 13,
        y,
        "Reusable by SysVars, Values, State, Derived and Panel controls.",
        st(p.muted),
    );
    y += 2;
    if let Some(draft) = state.band_draft.clone() {
        view.print(body.x, y, "Name", st(p.muted));
        let name_rect = Rect::new(body.x + 5, y, 24.min(body.w.saturating_sub(40)), 1);
        draw_var_field(
            view,
            name_rect,
            state,
            VariablesInput::BandName,
            if draft.name.is_empty() {
                "name"
            } else {
                &draft.name
            },
            draft.name.is_empty(),
            p,
            ticks,
            hits,
        );
        view.print(name_rect.right() + 2, y, "ID", st(p.muted));
        let id_rect = Rect::new(name_rect.right() + 5, y, 16, 1);
        draw_var_field(
            view,
            id_rect,
            state,
            VariablesInput::BandId,
            if draft.id.is_empty() { "id" } else { &draft.id },
            draft.id.is_empty(),
            p,
            ticks,
            hits,
        );
        draw_var_button(
            hits,
            view,
            Rect::new(id_rect.right() + 1, y, 7, 1),
            "Add",
            btn,
            VariablesAction::BandAddRow,
        );
        y += 1;
        view.print(body.x, y, "#", st(p.muted));
        view.print(body.x + 4, y, "Upper", st(p.muted));
        view.print(body.x + 16, y, "Op", st(p.muted));
        view.print(body.x + 20, y, "Color", st(p.muted));
        view.print(body.x + 32, y, "Text", st(p.muted));
        y += 1;
        let rows = draft.bands.len().min(6);
        for index in 0..rows {
            let Some(band) = draft.bands.get(index) else {
                break;
            };
            let ry = y + index as u16;
            view.print(body.x, ry, &format!("{:>2}", index + 1), st(p.muted));
            let upper_text = band.upper.map(super::app::fmt_num).unwrap_or_default();
            let upper_rect = Rect::new(body.x + 4, ry, 10, 1);
            draw_var_field(
                view,
                upper_rect,
                state,
                VariablesInput::BandUpper(index),
                if upper_text.is_empty() {
                    "open"
                } else {
                    &upper_text
                },
                upper_text.is_empty(),
                p,
                ticks,
                hits,
            );
            draw_var_button(
                hits,
                view,
                Rect::new(body.x + 16, ry, 3, 1),
                &format!("{} ▾", if band.inclusive { "≤" } else { "<" }),
                btn,
                VariablesAction::BandOpMenu(index),
            );
            let (color, color_style) = match band.color {
                Some(slot) => (
                    format!("{} ▾", super::theme::color_slot_name(slot)),
                    Style::new()
                        .fg(p.series[usize::from(slot) % p.series.len()])
                        .bg(p.button)
                        .bold(),
                ),
                None => ("None ▾".to_string(), btn),
            };
            draw_var_button(
                hits,
                view,
                Rect::new(body.x + 20, ry, 11, 1),
                &color,
                color_style,
                VariablesAction::BandColorMenu(index),
            );
            let text_rect = Rect::new(body.x + 32, ry, body.w.saturating_sub(41), 1);
            draw_var_field(
                view,
                text_rect,
                state,
                VariablesInput::BandText(index),
                if band.text.is_empty() {
                    "text"
                } else {
                    &band.text
                },
                band.text.is_empty(),
                p,
                ticks,
                hits,
            );
            draw_var_button(
                hits,
                view,
                Rect::new(body.right().saturating_sub(6), ry, 3, 1),
                "×",
                danger,
                VariablesAction::BandRemoveRow(index),
            );
        }
        y += rows as u16 + 1;
        let error = checked_band_set(&draft).err();
        if let Some(error) = &error {
            view.print(body.x, y, error, Style::new().fg(p.error));
        }
        draw_var_button(
            hits,
            view,
            Rect::new(body.right().saturating_sub(15), y, 7, 1),
            "Apply",
            primary,
            VariablesAction::BandApply,
        );
        draw_var_button(
            hits,
            view,
            Rect::new(body.right().saturating_sub(7), y, 7, 1),
            "Cancel",
            btn,
            VariablesAction::BandCancel,
        );
        y += 2;
    }
    let list = Rect::new(body.x, y, body.w, body.bottom().saturating_sub(y));
    let sets = &app.band_sets;
    let viewport = list.h.saturating_sub(1) as usize;
    state.scroll.set_len(sets.len());
    state.scroll.set_viewport(viewport as u16);
    if sets.is_empty() {
        view.print(
            list.x,
            list.y + 1,
            "No band sets — add one to reuse display rules.",
            st(p.dim),
        );
    } else {
        view.print(list.x, list.y, "Band set", st(p.muted));
        view.print(list.x + 32, list.y, "Bands", st(p.muted));
        let offset = state.scroll.offset();
        for (row, set) in sets.iter().enumerate().skip(offset).take(viewport) {
            let ry = list.y + 1 + (row - offset) as u16;
            if ry >= list.bottom() {
                break;
            }
            view.print(
                list.x,
                ry,
                &TableState::clip_text(&format!("{}  [{}]", set.name, set.id), 31),
                bold,
            );
            view.print(
                list.x + 32,
                ry,
                &TableState::clip_text(&format!("{} bands", set.bands.len()), 20),
                st(p.muted),
            );
            let actions_x = list.right().saturating_sub(8);
            view.print(actions_x, ry, "edit", Style::new().fg(p.accent).bold());
            hits.push((
                Rect::new(actions_x, ry, 4, 1),
                Hit::Variables(VariablesAction::BandEdit(set.id.clone())),
            ));
            view.print(actions_x + 5, ry, "×", Style::new().fg(p.error).bold());
            hits.push((
                Rect::new(actions_x + 5, ry, 1, 1),
                Hit::Variables(VariablesAction::BandDelete(set.id.clone())),
            ));
        }
    }
    let _ = danger;
}

fn draw_computed_tab(
    app: &Session,
    state: &mut VariablesModal,
    view: &mut View<'_>,
    body: Rect,
    p: &Palette,
    ticks: u64,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let bold = Style::new().fg(p.strong).bold();
    let error_style = Style::new().fg(p.error).bold();
    let refs = derived_references(app);
    let mut y = body.y;
    let list_h = if state.derived_editing.is_some() || !state.derived_name.is_empty() {
        4
    } else {
        5
    }
    .min(body.h / 3);
    let list = Rect::new(body.x, y, body.w, list_h);
    let defs = &app.derived_defs;
    let viewport = list.h.saturating_sub(1) as usize;
    state.scroll.set_len(defs.len());
    state.scroll.set_viewport(viewport as u16);
    if defs.is_empty() {
        view.print(list.x, list.y, "No computed channels yet.", st(p.dim));
        view.print(
            list.x,
            list.y + 1,
            "Define an expression below; the core samples each computed channel.",
            st(p.dim),
        );
    } else {
        view.print(list.x, list.y, "Computed channel", st(p.muted));
        view.print(list.x + 22, list.y, "Expression", st(p.muted));
        let offset = state.scroll.offset();
        for (row, def) in defs.iter().enumerate().skip(offset).take(viewport) {
            let ry = list.y + 1 + (row - offset) as u16;
            if ry >= list.bottom() {
                break;
            }
            view.print(
                list.x,
                ry,
                &TableState::clip_text(&format!("{} {}", def.name, def.unit), 21),
                bold,
            );
            view.print(
                list.x + 22,
                ry,
                &TableState::clip_text(&def.expression, list.w.saturating_sub(44)),
                st(p.text),
            );
            let actions_x = list.right().saturating_sub(13);
            view.print(actions_x, ry, "edit", Style::new().fg(p.accent).bold());
            hits.push((
                Rect::new(actions_x, ry, 4, 1),
                Hit::Variables(VariablesAction::DerivedEdit(def.id.clone())),
            ));
            view.print(actions_x + 5, ry, "remove", Style::new().fg(p.error).bold());
            hits.push((
                Rect::new(actions_x + 5, ry, 6, 1),
                Hit::Variables(VariablesAction::DerivedRemove(def.id.clone())),
            ));
        }
    }
    y += list_h + 1;
    view.print(body.x, y, "Name", st(p.muted));
    let name_rect = Rect::new(body.x + 5, y, 20.min(body.w / 4), 1);
    let name_display = if state.derived_name.is_empty() {
        "Speed error".to_string()
    } else {
        state.derived_name.clone()
    };
    draw_var_field(
        view,
        name_rect,
        state,
        VariablesInput::DerivedName,
        &name_display,
        state.derived_name.is_empty(),
        p,
        ticks,
        hits,
    );
    view.print(name_rect.right() + 2, y, "Unit", st(p.muted));
    let unit_rect = Rect::new(name_rect.right() + 7, y, 10, 1);
    let unit_display = if state.derived_unit.is_empty() {
        "km/h".to_string()
    } else {
        state.derived_unit.clone()
    };
    draw_var_field(
        view,
        unit_rect,
        state,
        VariablesInput::DerivedUnit,
        &unit_display,
        state.derived_unit.is_empty(),
        p,
        ticks,
        hits,
    );
    y += 1;
    view.print(body.x, y, "Expr", st(p.muted));
    let expr_rect = Rect::new(body.x + 5, y, body.w.saturating_sub(6), 1);
    let expr_display = if state.derived_expression.is_empty() {
        "[VehicleSpeed] - [WheelSpeedFL]".to_string()
    } else {
        state.derived_expression.clone()
    };
    draw_var_field(
        view,
        expr_rect,
        state,
        VariablesInput::DerivedExpr,
        &expr_display,
        state.derived_expression.is_empty(),
        p,
        ticks,
        hits,
    );
    y += 1;
    let ref_error = if state.derived_expression.trim().is_empty() {
        None
    } else {
        resolve_derived(&state.derived_expression, &refs).err()
    };
    let shown_error = if !state.derived_error.is_empty() {
        Some(state.derived_error.clone())
    } else {
        ref_error
    };
    view.print(
        body.x,
        y,
        &TableState::clip_text(
            shown_error.as_deref().unwrap_or(
                "Supports + - * /, comparisons, abs/sqrt/min/max/clamp/round/floor/ceil/sign/pow/log/log10/exp/mod/atan2 and moving_avg/min/max/rms/integral/slope/lowpass([signal][, seconds]); one stateful call per signal.",
            ),
            body.w,
        ),
        if shown_error.is_some() {
            Style::new().fg(p.error)
        } else {
            st(p.dim)
        },
    );
    y += 1;
    let apply_x = body.right().saturating_sub(28);
    draw_var_button(
        hits,
        view,
        Rect::new(apply_x, y, 9, 1),
        if state.derived_editing.is_some() {
            "Save"
        } else {
            "Add"
        },
        primary,
        VariablesAction::DerivedSave,
    );
    if state.derived_editing.is_some()
        || !state.derived_name.is_empty()
        || !state.derived_expression.is_empty()
    {
        draw_var_button(
            hits,
            view,
            Rect::new(apply_x + 10, y, 7, 1),
            "Cancel",
            btn,
            VariablesAction::DerivedClear,
        );
    }
    if !app.derived_defs.is_empty() {
        draw_var_button(
            hits,
            view,
            Rect::new(apply_x + 18, y, 10, 1),
            "Recompute",
            btn,
            VariablesAction::DerivedRecompute,
        );
    }
    y += 2;
    if body.bottom().saturating_sub(y) < 2 {
        return;
    }
    view.print(
        body.x,
        y,
        "Signals (click to insert [reference])",
        st(p.muted),
    );
    y += 1;
    let list = Rect::new(body.x, y, body.w, body.bottom().saturating_sub(y));
    let viewport = list.h.max(1) as usize;
    state.ref_scroll.set_len(refs.len());
    state.ref_scroll.set_viewport(viewport as u16);
    if refs.is_empty() {
        view.print(
            list.x,
            list.y,
            "Load a description file to reference signals here.",
            st(p.dim),
        );
        return;
    }
    let offset = state.ref_scroll.offset();
    for (index, reference) in refs.iter().enumerate().skip(offset).take(viewport) {
        let ry = list.y + (index - offset) as u16;
        if ry >= list.bottom() {
            break;
        }
        let label = if reference.bus == "derived" {
            format!("computed / {}", reference.name)
        } else {
            format!(
                "{} / {} / {}",
                reference.bus,
                reference.frame.as_deref().unwrap_or("signals"),
                reference.name
            )
        };
        view.print(
            list.x,
            ry,
            &TableState::clip_text(&label, list.w),
            st(p.text),
        );
        hits.push((
            Rect::new(list.x, ry, list.w, 1),
            Hit::Variables(VariablesAction::DerivedInsert(insert_token(
                reference, &refs,
            ))),
        ));
    }
    let _ = error_style;
}
