//! Native Node Scripts window built on canvat's grid-first code editor.

use std::collections::{HashMap, HashSet};

use canvat::{
    CodeEditorOptions, CodeEditorState, CodeEditorStyle, Diagnostic, EditorEvent, Key, KeyEvent,
    Line, MouseButton, MouseEvent, MouseKind, Rect, Style, TableState, TextInputOptions,
    TextInputState, View, text_width,
};

use super::app::{Hit, MenuAction, Modal, NativeApp, Ui};
use super::form;
use super::scripts_language::RxcanLanguage;
use super::theme::{self, Palette, st};
use crate::app::App as Session;
use crate::bus::BusCommand;
use crate::script::debug::DebugView;

const TEMPLATE: &str = "on start {\n    print(\"node online\");\n}\n\non timer 1000 {\n    // let cmd = frame(EngineStatus);\n    // cmd.EngineSpeed = 1000;\n    // send_frame(cmd);\n}\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ScriptsInput {
    Rename(u64),
    NewName,
}

#[derive(Clone, Debug)]
pub(super) enum ScriptsAction {
    Select(u64),
    ToggleNew,
    AddNew,
    NewBusMenu,
    SetNewBus(u8),
    NewBindMenu,
    SetNewBind(usize),
    ToggleEnabled { id: u64, on: bool },
    StartInput(ScriptsInput),
    Check,
    Apply,
    Revert,
    Template,
    Load,
    Save,
    SaveAs,
    RemoveAsk(u64),
    RemoveConfirm(u64),
    RemoveCancel,
    ToggleHelp,
    ToggleWrap,
    ToggleFullscreen,
    JumpLine(u32),
    DebugArm,
    DebugContinue,
    DebugStep,
    DebugStepOver,
    DebugStepOut,
    DebugPause,
    DebugStop,
    Close,
    CancelInput,
}

pub(super) struct ScriptsModal {
    pub(super) selected: Option<u64>,
    pub(super) drafts: HashMap<u64, String>,
    pub(super) editing: HashSet<u64>,
    pub(super) checked_drafts: HashMap<u64, String>,
    pub(super) synced_source: HashMap<u64, String>,
    pub(super) editor: CodeEditorState,
    pub(super) editor_id: Option<u64>,
    pub(super) breakpoints: HashMap<u64, Vec<u32>>,
    pub(super) last_debug_line: Option<u32>,
    pub(super) debug_armed: bool,
    pub(super) debug_view: Option<DebugView>,
    pub(super) debug_error: String,
    pub(super) input: Option<(ScriptsInput, TextInputState)>,
    pub(super) new_open: bool,
    pub(super) new_name: String,
    pub(super) new_channel: u8,
    pub(super) new_bind: usize,
    pub(super) confirm_remove: Option<u64>,
    pub(super) help_open: bool,
    pub(super) fullscreen: bool,
    pub(super) error: String,
    pub(super) list_scroll: canvat::ScrollState,
}

impl ScriptsModal {
    pub(super) fn new() -> Self {
        let options = CodeEditorOptions {
            line_numbers: true,
            breakpoint_gutter: true,
            fold_gutter: true,
            tab_width: 4,
            auto_indent: true,
            auto_close_brackets: true,
            soft_wrap: true,
            blink_half_period: 5,
        };
        Self {
            selected: None,
            drafts: HashMap::new(),
            editing: HashSet::new(),
            checked_drafts: HashMap::new(),
            synced_source: HashMap::new(),
            editor: CodeEditorState::new().with_options(options),
            editor_id: None,
            breakpoints: HashMap::new(),
            last_debug_line: None,
            debug_armed: false,
            debug_view: None,
            debug_error: String::new(),
            input: None,
            new_open: false,
            new_name: String::new(),
            new_channel: 0,
            new_bind: 0,
            confirm_remove: None,
            help_open: false,
            fullscreen: false,
            error: String::new(),
            list_scroll: canvat::ScrollState::new(),
        }
    }
}

fn scripts_language(app: &Session, selected: Option<u64>) -> RxcanLanguage {
    let channel = selected
        .and_then(|id| app.snap.nodes.iter().find(|node| node.id == id))
        .map(|node| node.channel);
    let mut messages = Vec::new();
    if let Some(channel) = channel
        && let Some(db) = app
            .snap
            .channels
            .get(channel as usize)
            .and_then(|channel| channel.dbc.as_ref())
    {
        for key in &db.order {
            let (id, extended) = *key;
            if let Some(message) = db.messages.get(key)
                && !message.name.is_empty()
            {
                messages.push((
                    message.name.clone(),
                    format!("message 0x{id:X}{}", if extended { " ext" } else { "" }),
                ));
            }
        }
    }
    RxcanLanguage::new(messages)
}

pub(super) fn sync_scripts_modal(app: &Session, state: &mut ScriptsModal) {
    if state.debug_armed {
        let view = crate::script::debug::view();
        if let Some(note) = &view.note {
            state.debug_error = note.clone();
        }
        state.debug_view = Some(view.clone());
        if !view.enabled {
            state.debug_armed = false;
        }
    }
    let nodes = &app.snap.nodes;
    if nodes.is_empty() {
        state.selected = None;
        state.editor_id = None;
        return;
    }
    let valid = state
        .selected
        .is_some_and(|id| nodes.iter().any(|node| node.id == id));
    if !valid {
        let first = nodes[0].id;
        state.selected = Some(first);
        state.editor_id = None;
    }
    let Some(id) = state.selected else {
        return;
    };
    let Some(node) = nodes.iter().find(|node| node.id == id) else {
        return;
    };
    if !state.editing.contains(&id)
        && state.synced_source.get(&id).map(String::as_str) != Some(node.source.as_str())
    {
        let source = node.source.clone();
        state.drafts.insert(id, source.clone());
        state.synced_source.insert(id, source.clone());
        if state.editor_id == Some(id) && state.editor.text() != source {
            state.editor.set_text(&source, true);
            state.editor_id = Some(id);
        }
    }
    state
        .drafts
        .entry(id)
        .or_insert_with(|| node.source.clone());
    if state.editor_id != Some(id) {
        let text = state.drafts.get(&id).cloned().unwrap_or_default();
        state.editor.set_text(&text, true);
        let lines = state.breakpoints.get(&id).cloned().unwrap_or_default();
        state.editor.set_breakpoints(&lines);
        state.editor_id = Some(id);
        state.last_debug_line = None;
    }
}

fn debug_paused(state: &ScriptsModal, id: u64) -> bool {
    state.debug_armed
        && state
            .debug_view
            .as_ref()
            .is_some_and(|view| view.paused && view.node == Some(id))
}

impl NativeApp {
    pub(super) fn handle_scripts_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
            sync_scripts_modal(&self.session, state);
        }
        let confirm = matches!(
            &self.ui.modal,
            Some(Modal::Scripts(state)) if state.confirm_remove.is_some()
        );
        if confirm {
            match ev.key {
                Key::Esc => self.execute_scripts_action(ScriptsAction::RemoveCancel),
                Key::Enter => {
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_ref()
                        && let Some(id) = state.confirm_remove
                    {
                        self.execute_scripts_action(ScriptsAction::RemoveConfirm(id));
                    }
                }
                _ => {}
            }
            return;
        }
        let help = matches!(
            &self.ui.modal,
            Some(Modal::Scripts(state)) if state.help_open
        );
        if help {
            if matches!(ev.key, Key::Esc | Key::Enter | Key::F(1)) {
                self.execute_scripts_action(ScriptsAction::ToggleHelp);
            }
            return;
        }
        let editing = matches!(
            &self.ui.modal,
            Some(Modal::Scripts(state)) if state.input.is_some()
        );
        if editing {
            match ev.key {
                Key::Esc => {
                    self.execute_scripts_action(ScriptsAction::CancelInput);
                    return;
                }
                Key::Enter => {
                    let _ = self.commit_scripts_input();
                    return;
                }
                _ => {}
            }
            if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut()
                && let Some((_, input)) = state.input.as_mut()
            {
                input.handle_key(ev, ticks);
            }
            return;
        }
        if ev.ctrl && !ev.alt && matches!(ev.key, Key::Up | Key::Down) {
            let delta = if ev.key == Key::Up { -1 } else { 1 };
            self.scripts_select_relative(delta);
            return;
        }
        if ev.key == Key::F(1) && !ev.ctrl && !ev.alt {
            self.execute_scripts_action(ScriptsAction::ToggleHelp);
            return;
        }
        let popup = match &self.ui.modal {
            Some(Modal::Scripts(state)) => state.editor.has_popup(),
            _ => false,
        };
        if ev.key == Key::Esc && !popup {
            self.execute_scripts_action(ScriptsAction::Close);
            return;
        }
        let language = match &self.ui.modal {
            Some(Modal::Scripts(state)) => scripts_language(&self.session, state.selected),
            _ => RxcanLanguage::default(),
        };
        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
            state.editor.handle_key(ev, ticks, &language);
        }
        self.process_scripts_events();
    }

    fn scripts_select_relative(&mut self, delta: i64) {
        let ids: Vec<u64> = self.session.snap.nodes.iter().map(|n| n.id).collect();
        if ids.is_empty() {
            return;
        }
        let current = match &self.ui.modal {
            Some(Modal::Scripts(state)) => state
                .selected
                .and_then(|id| ids.iter().position(|candidate| *candidate == id)),
            _ => None,
        };
        let index = match current {
            Some(index) => (index as i64 + delta).clamp(0, ids.len() as i64 - 1) as usize,
            None => 0,
        };
        let id = ids[index];
        self.scripts_select(id);
    }

    fn scripts_select(&mut self, id: u64) {
        let same =
            matches!(&self.ui.modal, Some(Modal::Scripts(state)) if state.selected == Some(id));
        if same {
            return;
        }
        let _ = crate::script::debug::stop();
        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
            state.selected = Some(id);
            state.editor_id = None;
            state.debug_armed = false;
            state.debug_view = None;
            state.debug_error.clear();
            state.last_debug_line = None;
            state.input = None;
            state.confirm_remove = None;
            state.help_open = false;
            state.error.clear();
        }
        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
            sync_scripts_modal(&self.session, state);
        }
    }

    fn scripts_finish_input(&mut self, result: Result<(), String>) -> bool {
        match result {
            Ok(()) => {
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.input = None;
                    state.error.clear();
                }
                true
            }
            Err(error) => {
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.error = error;
                }
                false
            }
        }
    }

    fn start_scripts_input(&mut self, key: ScriptsInput) {
        let same = matches!(
            &self.ui.modal,
            Some(Modal::Scripts(state)) if state.input.as_ref().is_some_and(|(active, _)| *active == key)
        );
        if same {
            return;
        }
        if !self.commit_scripts_input() {
            return;
        }
        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
            sync_scripts_modal(&self.session, state);
        }
        let prefill = match &key {
            ScriptsInput::Rename(id) => self
                .session
                .snap
                .nodes
                .iter()
                .find(|node| node.id == *id)
                .map(|node| node.name.clone()),
            ScriptsInput::NewName => match &self.ui.modal {
                Some(Modal::Scripts(state)) => Some(state.new_name.clone()),
                _ => None,
            },
        };
        let Some(prefill) = prefill else {
            return;
        };
        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
            state.input = Some((key, TextInputState::with_text(prefill)));
            state.error.clear();
        }
    }

    pub(super) fn commit_scripts_input(&mut self) -> bool {
        let Some((key, text)) = (match &self.ui.modal {
            Some(Modal::Scripts(state)) => state
                .input
                .as_ref()
                .map(|(key, input)| (key.clone(), input.text().to_string())),
            _ => None,
        }) else {
            return true;
        };
        let result = match key {
            ScriptsInput::Rename(id) => {
                let name = text.trim().to_string();
                if name.is_empty() {
                    Err("script name must not be empty".to_string())
                } else {
                    let current = self
                        .session
                        .snap
                        .nodes
                        .iter()
                        .find(|node| node.id == id)
                        .map(|node| node.name.clone());
                    if current.as_deref() != Some(name.as_str()) {
                        self.session.send(BusCommand::SetNodeName { id, name });
                    }
                    Ok(())
                }
            }
            ScriptsInput::NewName => {
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.new_name = text;
                }
                Ok(())
            }
        };
        self.scripts_finish_input(result)
    }

    fn scripts_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
            state.error = message.clone();
        }
        self.session.fail(message);
    }

    pub(super) fn process_scripts_events(&mut self) {
        let events = match &mut self.ui.modal {
            Some(Modal::Scripts(state)) => state.editor.drain_events(),
            _ => return,
        };
        if events.is_empty() {
            return;
        }
        let mut save_requested = false;
        for event in events {
            match event {
                EditorEvent::Changed | EditorEvent::CompletionAccepted => {
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut()
                        && let Some(id) = state.selected
                    {
                        let text = state.editor.text().to_string();
                        state.drafts.insert(id, text);
                        state.editing.insert(id);
                        state.checked_drafts.remove(&id);
                        state.error.clear();
                    }
                }
                EditorEvent::SaveRequested => save_requested = true,
                EditorEvent::BreakpointToggled(_) => {
                    let mut update = None;
                    let mut lines = Vec::new();
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut()
                        && let Some(id) = state.selected
                    {
                        lines = state.editor.breakpoints();
                        state.breakpoints.insert(id, lines.clone());
                        if state.debug_armed {
                            update = Some(crate::script::debug::set_breakpoints(lines.clone()));
                        }
                    }
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                        if let Some(view) = update {
                            state.debug_view = Some(view);
                        }
                        let _ = lines;
                    }
                }
                _ => {}
            }
        }
        if save_requested {
            let linked = match &self.ui.modal {
                Some(Modal::Scripts(state)) => state.selected.and_then(|id| {
                    self.session
                        .snap
                        .nodes
                        .iter()
                        .find(|node| node.id == id)
                        .and_then(|node| node.file_path.clone())
                        .filter(|path| !path.trim().is_empty())
                }),
                _ => None,
            };
            if linked.is_some() {
                self.execute_scripts_action(ScriptsAction::Save);
            } else {
                self.execute_scripts_action(ScriptsAction::SaveAs);
            }
        }
    }

    fn scripts_current_node(&self) -> Option<crate::bus::NodeView> {
        let id = match &self.ui.modal {
            Some(Modal::Scripts(state)) => state.selected?,
            _ => return None,
        };
        self.session
            .snap
            .nodes
            .iter()
            .find(|node| node.id == id)
            .cloned()
    }

    fn scripts_draft(&self) -> String {
        match &self.ui.modal {
            Some(Modal::Scripts(state)) => state
                .selected
                .and_then(|id| state.drafts.get(&id).cloned())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    pub(super) fn execute_scripts_action(&mut self, action: ScriptsAction) {
        if matches!(action, ScriptsAction::Close) {
            if !matches!(&self.ui.modal, Some(Modal::Scripts(state)) if !state.debug_armed) {
                let _ = crate::script::debug::stop();
            }
            self.ui.modal = None;
            return;
        }
        if matches!(action, ScriptsAction::CancelInput) {
            if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                state.input = None;
                state.error.clear();
            }
            return;
        }
        if matches!(action, ScriptsAction::RemoveCancel) {
            if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                state.confirm_remove = None;
                state.error.clear();
            }
            return;
        }
        if let ScriptsAction::StartInput(key) = &action {
            self.start_scripts_input(key.clone());
            self.position_started_text_input();
            return;
        }
        if matches!(action, ScriptsAction::ToggleHelp) {
            if !self.commit_scripts_input() {
                return;
            }
            if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                state.help_open = !state.help_open;
                state.error.clear();
            }
            return;
        }
        if matches!(action, ScriptsAction::ToggleFullscreen) {
            if !self.commit_scripts_input() {
                return;
            }
            if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                state.fullscreen = !state.fullscreen;
            }
            return;
        }
        if matches!(action, ScriptsAction::ToggleWrap) {
            if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                let mut options = state.editor.options();
                options.soft_wrap = !options.soft_wrap;
                state.editor.set_options(options);
                state.error.clear();
            }
            return;
        }
        if matches!(action, ScriptsAction::Select(_)) {
            if !self.commit_scripts_input() {
                return;
            }
        } else if !self.commit_scripts_input() {
            return;
        }
        match action {
            ScriptsAction::Select(id) => {
                self.scripts_select(id);
            }
            ScriptsAction::ToggleNew => {
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.new_open = !state.new_open;
                    state.new_bind = 0;
                    state.error.clear();
                    if let Some((bus, _)) = super::model::can_bus_choices(&self.session).first()
                        && !self
                            .session
                            .snap
                            .channels
                            .iter()
                            .enumerate()
                            .any(|(index, _)| index as u8 == state.new_channel)
                    {
                        state.new_channel = *bus;
                    }
                }
            }
            ScriptsAction::NewBusMenu => {
                let buses = super::model::can_bus_choices(&self.session);
                if buses.is_empty() {
                    self.scripts_error("Add a CAN bus in Setup → Buses first");
                    return;
                }
                let current = match &self.ui.modal {
                    Some(Modal::Scripts(state)) => state.new_channel,
                    _ => return,
                };
                self.open_dropdown(
                    buses
                        .into_iter()
                        .map(|(bus, name)| {
                            (
                                name,
                                bus == current,
                                MenuAction::ScriptsCmd(ScriptsAction::SetNewBus(bus)),
                            )
                        })
                        .collect(),
                );
            }
            ScriptsAction::SetNewBus(bus) => {
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.new_channel = bus;
                    state.new_bind = 0;
                    state.error.clear();
                }
            }
            ScriptsAction::NewBindMenu => {
                let choices = self.scripts_bind_choices();
                if choices.len() <= 1 {
                    return;
                }
                let current = match &self.ui.modal {
                    Some(Modal::Scripts(state)) => state.new_bind,
                    _ => return,
                };
                self.open_dropdown(
                    choices
                        .into_iter()
                        .enumerate()
                        .map(|(index, choice)| {
                            let label = choice
                                .map(|(_, name)| name)
                                .unwrap_or_else(|| "unbound".to_string());
                            (
                                label,
                                index == current,
                                MenuAction::ScriptsCmd(ScriptsAction::SetNewBind(index)),
                            )
                        })
                        .collect(),
                );
            }
            ScriptsAction::SetNewBind(index) => {
                let count = self.scripts_bind_choices().len();
                if index < count
                    && let Some(Modal::Scripts(state)) = self.ui.modal.as_mut()
                {
                    state.new_bind = index;
                    state.error.clear();
                }
            }
            ScriptsAction::AddNew => {
                let choices = self.scripts_bind_choices();
                let (name, channel, bind) = match &self.ui.modal {
                    Some(Modal::Scripts(state)) => (
                        if state.new_name.trim().is_empty() {
                            format!("Node {}", self.session.snap.nodes.len() + 1)
                        } else {
                            state.new_name.trim().to_string()
                        },
                        state.new_channel,
                        choices.get(state.new_bind).cloned().flatten(),
                    ),
                    _ => return,
                };
                if !self
                    .session
                    .snap
                    .channels
                    .iter()
                    .enumerate()
                    .any(|(index, _)| index as u8 == channel)
                {
                    self.scripts_error("Add a CAN bus in Setup → Buses first");
                    return;
                }
                self.session.send(BusCommand::AddNode {
                    name,
                    channel,
                    attached: bind,
                });
                self.session.settle();
                let newest = self.session.snap.nodes.iter().map(|n| n.id).max();
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.new_open = false;
                    state.new_name.clear();
                    state.new_bind = 0;
                    state.error.clear();
                    if let Some(id) = newest {
                        state.selected = Some(id);
                        state.editor_id = None;
                        state.editing.remove(&id);
                        state.drafts.remove(&id);
                        state.checked_drafts.remove(&id);
                    }
                }
                if let Some(newest) = newest {
                    let _ = newest;
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                        sync_scripts_modal(&self.session, state);
                    }
                }
            }
            ScriptsAction::ToggleEnabled { id, on } => {
                self.session.send(BusCommand::SetNodeEnabled { id, on });
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            ScriptsAction::Check => {
                let Some(node) = self.scripts_current_node() else {
                    return;
                };
                if debug_paused_any(&self.ui.modal) {
                    self.scripts_error("Continue or stop the debugger first");
                    return;
                }
                let draft = self.scripts_draft();
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.checked_drafts.insert(node.id, draft.clone());
                    state.error.clear();
                }
                self.session.send(BusCommand::CheckNodeSource {
                    id: node.id,
                    source: draft,
                });
            }
            ScriptsAction::Apply => {
                let Some(node) = self.scripts_current_node() else {
                    return;
                };
                let draft = self.scripts_draft();
                let paused = debug_paused_any(&self.ui.modal);
                let linked = node
                    .file_path
                    .as_deref()
                    .is_some_and(|path| !path.trim().is_empty());
                let checked = node.checked_source.as_deref() == Some(draft.as_str())
                    && node.check_issue.is_none();
                let apply_dirty = draft != node.source;
                let problem = if paused {
                    Some("Continue or stop the debugger first")
                } else if !linked {
                    Some("Save As a .rxcan file before applying")
                } else if !checked {
                    Some("Check the script before applying")
                } else if !apply_dirty {
                    Some("Already applied")
                } else {
                    None
                };
                if let Some(problem) = problem {
                    self.scripts_error(problem);
                    return;
                }
                self.session.send(BusCommand::SetNodeSource {
                    id: node.id,
                    source: draft,
                });
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.editing.remove(&node.id);
                    state.synced_source.remove(&node.id);
                    state.error.clear();
                }
            }
            ScriptsAction::Revert => {
                let Some(node) = self.scripts_current_node() else {
                    return;
                };
                let text = if !node.file_source.is_empty() {
                    node.file_source.clone()
                } else {
                    node.source.clone()
                };
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.drafts.insert(node.id, text.clone());
                    state.editing.insert(node.id);
                    state.checked_drafts.remove(&node.id);
                    state.error.clear();
                    if state.editor_id == Some(node.id) {
                        state.editor.set_text(&text, true);
                        state.editor_id = Some(node.id);
                    }
                }
            }
            ScriptsAction::Template => {
                let Some(node) = self.scripts_current_node() else {
                    return;
                };
                if debug_paused_any(&self.ui.modal) {
                    self.scripts_error("Continue or stop the debugger first");
                    return;
                }
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.drafts.insert(node.id, TEMPLATE.to_string());
                    state.editing.insert(node.id);
                    state.checked_drafts.remove(&node.id);
                    state.error.clear();
                    if state.editor_id == Some(node.id) {
                        state.editor.set_text(TEMPLATE, false);
                    }
                }
                self.process_scripts_events();
            }
            ScriptsAction::Load => {
                let Some(node) = self.scripts_current_node() else {
                    return;
                };
                if debug_paused_any(&self.ui.modal) {
                    self.scripts_error("Continue or stop the debugger first");
                    return;
                }
                let filters = [("rxcan script (*.rxcan)", "*.rxcan")];
                let Some(path) = NativeApp::pick_open_path_owner(
                    self.ui.window_handle,
                    "Load .rxcan script",
                    filters.to_vec(),
                ) else {
                    return;
                };
                match std::fs::read_to_string(&path) {
                    Ok(source) => {
                        let path_text = path.to_string_lossy().into_owned();
                        self.session.status = format!("script loaded: {path_text}");
                        self.session.send(BusCommand::SetNodeFile {
                            id: node.id,
                            path: path_text,
                            file_source: source.clone(),
                        });
                        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                            state.drafts.insert(node.id, source.clone());
                            state.editing.insert(node.id);
                            state.checked_drafts.remove(&node.id);
                            state.error.clear();
                            if state.editor_id == Some(node.id) {
                                state.editor.set_text(&source, true);
                            }
                        }
                    }
                    Err(error) => {
                        self.scripts_error(format!("script load failed: {error}"));
                    }
                }
            }
            ScriptsAction::Save => {
                let Some(node) = self.scripts_current_node() else {
                    return;
                };
                let draft = self.scripts_draft();
                let paused = debug_paused_any(&self.ui.modal);
                let file_dirty = draft != node.file_source;
                let linked = node
                    .file_path
                    .clone()
                    .filter(|path| !path.trim().is_empty());
                let problem = if paused {
                    Some("Continue or stop the debugger first")
                } else if linked.is_none() {
                    Some("script has no file; use Save As")
                } else if !file_dirty {
                    Some("No unsaved file changes")
                } else {
                    None
                };
                if let Some(problem) = problem {
                    self.scripts_error(problem);
                    return;
                }
                let Some(path) = linked else {
                    return;
                };
                match std::fs::write(&path, &draft) {
                    Ok(()) => {
                        self.session.status = format!("script saved: {path}");
                        self.session.send(BusCommand::SetNodeFile {
                            id: node.id,
                            path: path.clone(),
                            file_source: draft,
                        });
                        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                            state.error.clear();
                        }
                    }
                    Err(error) => {
                        self.scripts_error(format!("script save failed: {error}"));
                    }
                }
            }
            ScriptsAction::SaveAs => {
                let Some(node) = self.scripts_current_node() else {
                    return;
                };
                if debug_paused_any(&self.ui.modal) {
                    self.scripts_error("Continue or stop the debugger first");
                    return;
                }
                let draft = self.scripts_draft();
                let initial = format!("{}.rxcan", node.name);
                let Some(path) = NativeApp::pick_save_path_owner(
                    self.ui.window_handle,
                    "Save script as",
                    &initial,
                    "rxcan",
                ) else {
                    return;
                };
                let path_text = path.to_string_lossy().into_owned();
                match std::fs::write(&path, &draft) {
                    Ok(()) => {
                        self.session.status = format!("script saved: {path_text}");
                        self.session.send(BusCommand::SetNodeFile {
                            id: node.id,
                            path: path_text,
                            file_source: draft,
                        });
                        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                            state.error.clear();
                        }
                    }
                    Err(error) => {
                        self.scripts_error(format!("script save failed: {error}"));
                    }
                }
            }
            ScriptsAction::RemoveAsk(id) => {
                let paused = debug_paused_any(&self.ui.modal);
                if paused {
                    self.scripts_error("Continue or stop the debugger first");
                    return;
                }
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.confirm_remove = Some(id);
                    state.error.clear();
                }
            }
            ScriptsAction::RemoveConfirm(id) => {
                let paused = debug_paused_any(&self.ui.modal);
                if paused {
                    self.execute_scripts_action(ScriptsAction::RemoveCancel);
                    self.scripts_error("Continue or stop the debugger first");
                    return;
                }
                let _ = crate::script::debug::stop();
                self.session.send(BusCommand::RemoveNode { id });
                self.session.settle();
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.confirm_remove = None;
                    state.drafts.remove(&id);
                    state.editing.remove(&id);
                    state.checked_drafts.remove(&id);
                    state.breakpoints.remove(&id);
                    state.synced_source.remove(&id);
                    if state.selected == Some(id) {
                        state.selected = None;
                        state.editor_id = None;
                    }
                    state.debug_armed = false;
                    state.debug_view = None;
                    state.debug_error.clear();
                    state.editor_id = None;
                    state.error.clear();
                }
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    sync_scripts_modal(&self.session, state);
                }
            }
            ScriptsAction::ToggleHelp => {}
            ScriptsAction::ToggleWrap => {}
            ScriptsAction::ToggleFullscreen => {}
            ScriptsAction::JumpLine(line) => {
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.editor.reveal(line, 1);
                }
            }
            ScriptsAction::DebugArm => {
                let Some(node) = self.scripts_current_node() else {
                    return;
                };
                let draft = self.scripts_draft();
                let paused = debug_paused_any(&self.ui.modal);
                let apply_dirty = draft != node.source;
                let problem = if paused {
                    Some("Continue or stop the debugger first")
                } else if !node.enabled {
                    Some("Enable the script first")
                } else if apply_dirty {
                    Some("Apply changes before debugging")
                } else {
                    None
                };
                if let Some(problem) = problem {
                    self.scripts_error(problem);
                    return;
                }
                let lines = match &self.ui.modal {
                    Some(Modal::Scripts(state)) => state
                        .breakpoints
                        .get(&node.id)
                        .cloned()
                        .unwrap_or_else(|| state.editor.breakpoints()),
                    _ => Vec::new(),
                };
                let view = crate::script::debug::arm(node.id, lines);
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.debug_armed = true;
                    state.debug_view = Some(view);
                    state.debug_error.clear();
                    state.error.clear();
                }
            }
            ScriptsAction::DebugContinue => {
                let paused = debug_paused_any(&self.ui.modal);
                if paused {
                    let view =
                        crate::script::debug::resume(crate::script::debug::StepMode::Continue);
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                        state.debug_view = Some(view);
                    }
                }
            }
            ScriptsAction::DebugStep => {
                let paused = debug_paused_any(&self.ui.modal);
                if paused {
                    let view = crate::script::debug::resume(crate::script::debug::StepMode::Into);
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                        state.debug_view = Some(view);
                    }
                }
            }
            ScriptsAction::DebugStepOver => {
                let paused = debug_paused_any(&self.ui.modal);
                if paused {
                    let view = crate::script::debug::resume(crate::script::debug::StepMode::Over);
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                        state.debug_view = Some(view);
                    }
                }
            }
            ScriptsAction::DebugStepOut => {
                let paused = debug_paused_any(&self.ui.modal);
                if paused {
                    let view = crate::script::debug::resume(crate::script::debug::StepMode::Out);
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                        state.debug_view = Some(view);
                    }
                }
            }
            ScriptsAction::DebugPause => {
                let armed =
                    matches!(&self.ui.modal, Some(Modal::Scripts(state)) if state.debug_armed);
                if armed && !debug_paused_any(&self.ui.modal) {
                    let view = crate::script::debug::pause();
                    if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                        state.debug_view = Some(view);
                    }
                }
            }
            ScriptsAction::DebugStop => {
                let _ = crate::script::debug::stop();
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
                    state.debug_armed = false;
                    state.debug_view = None;
                    state.debug_error.clear();
                    state.error.clear();
                }
            }
            ScriptsAction::Close
            | ScriptsAction::StartInput(_)
            | ScriptsAction::RemoveCancel
            | ScriptsAction::CancelInput => {}
        }
    }

    fn scripts_bind_choices(&self) -> Vec<Option<(u8, String)>> {
        let channel = match &self.ui.modal {
            Some(Modal::Scripts(state)) => state.new_channel,
            _ => 0,
        };
        let mut choices = vec![None];
        if let Some(channel_view) = self.session.snap.channels.get(channel as usize)
            && let Some(db) = channel_view.dbc.as_ref()
        {
            for node in &db.nodes {
                choices.push(Some((channel, node.clone())));
            }
        }
        choices
    }

    pub(super) fn handle_scripts_mouse(&mut self, m: MouseEvent) {
        if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut() {
            sync_scripts_modal(&self.session, state);
        }
        let confirm =
            matches!(&self.ui.modal, Some(Modal::Scripts(state)) if state.confirm_remove.is_some());
        let help = matches!(&self.ui.modal, Some(Modal::Scripts(state)) if state.help_open);
        if confirm || help {
            if let MouseKind::Down(button) = m.kind
                && button == MouseButton::Left
            {
                let hit = self.take_modal_hit(m);
                match hit {
                    Some(Hit::Scripts(ScriptsAction::RemoveConfirm(_))) if confirm => {
                        self.execute_scripts_action(ScriptsAction::RemoveConfirm(
                            match &self.ui.modal {
                                Some(Modal::Scripts(state)) => {
                                    state.confirm_remove.unwrap_or_default()
                                }
                                _ => 0,
                            },
                        ));
                    }
                    Some(Hit::Scripts(ScriptsAction::RemoveCancel)) if confirm => {
                        self.execute_scripts_action(ScriptsAction::RemoveCancel);
                    }
                    Some(Hit::Scripts(ScriptsAction::ToggleHelp)) if help => {
                        self.execute_scripts_action(ScriptsAction::ToggleHelp);
                    }
                    _ => {}
                }
            }
            return;
        }
        let editing =
            matches!(&self.ui.modal, Some(Modal::Scripts(state)) if state.input.is_some());
        let editor_area = self.ui.modal_editor;
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
            let in_editor = editor_area.is_some_and(|rect| rect.contains(m.x, m.y));
            if in_editor && !editing {
                let language = match &self.ui.modal {
                    Some(Modal::Scripts(state)) => scripts_language(&self.session, state.selected),
                    _ => RxcanLanguage::default(),
                };
                let mut handled = false;
                if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut()
                    && let Some(rect) = editor_area
                {
                    // 编辑器内滚轮交给 canvat：补全弹层打开时只滚动候选窗口并保持选中项。
                    handled = state.editor.handle_mouse(rect, m, &language).handled;
                }
                if handled {
                    self.process_scripts_events();
                    return;
                }
            }
            if let Some(list) = self.ui.modal_list
                && let Some(Modal::Scripts(state)) = self.ui.modal.as_mut()
            {
                state.list_scroll.handle_mouse(list, m);
            }
            return;
        }
        let in_editor = editor_area.is_some_and(|rect| {
            rect.contains(m.x, m.y)
                || matches!(&self.ui.modal, Some(Modal::Scripts(state)) if state.editor.is_dragging())
        });
        if in_editor && !editing {
            let language = match &self.ui.modal {
                Some(Modal::Scripts(state)) => scripts_language(&self.session, state.selected),
                _ => RxcanLanguage::default(),
            };
            let mut changed = false;
            if let Some(Modal::Scripts(state)) = self.ui.modal.as_mut()
                && let Some(rect) = editor_area
            {
                let outcome = state.editor.handle_mouse(rect, m, &language);
                changed = outcome.handled;
            }
            if changed {
                self.process_scripts_events();
                return;
            }
        }
        if let MouseKind::Down(button) = m.kind {
            let hit = self.take_modal_hit(m);
            if button == MouseButton::Left {
                match hit {
                    Some(Hit::Scripts(action)) => self.execute_scripts_action(action),
                    None => {
                        let _ = self.commit_scripts_input();
                    }
                    _ => {}
                }
            }
        }
    }
}

fn debug_paused_any(modal: &Option<Modal>) -> bool {
    matches!(
        modal,
        Some(Modal::Scripts(state)) if state.selected.is_some_and(|id| debug_paused(state, id))
    )
}

fn draw_script_button(
    hits: &mut Vec<(Rect, Hit)>,
    view: &mut View<'_>,
    rect: Rect,
    label: &str,
    style: Style,
    action: ScriptsAction,
    enabled: bool,
) {
    if rect.is_empty() {
        return;
    }
    theme::render_button(view, rect, label, style, enabled);
    hits.push((rect, Hit::Scripts(action)));
}

#[allow(clippy::too_many_arguments)]
fn draw_script_field(
    view: &mut View<'_>,
    rect: Rect,
    state: &mut ScriptsModal,
    key: ScriptsInput,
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
                theme::primary_style(p),
            )
            .placeholder("Name")
            .background(Style::new().fg(p.text).bg(p.input));
        input.render(view, rect, ticks, &options);
        hits.push((rect, Hit::Scripts(ScriptsAction::StartInput(key))));
        return;
    }
    view.fill_bg(rect, p.input);
    let text = format!(" {display}");
    let style = Style::new()
        .fg(if placeholder { p.dim } else { p.text })
        .bg(p.input);
    view.print(rect.x, rect.y, &TableState::clip_text(&text, rect.w), style);
    hits.push((rect, Hit::Scripts(ScriptsAction::StartInput(key))));
}

pub(super) fn draw_scripts_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let ticks = ui.ticks;
    let language = match &ui.modal {
        Some(Modal::Scripts(state)) => scripts_language(app, state.selected),
        _ => RxcanLanguage::default(),
    };
    let fullscreen = matches!(&ui.modal, Some(Modal::Scripts(state)) if state.fullscreen);
    let rect = if fullscreen {
        // Keep the application title/menu row visible so the Collapse and
        // Esc buttons never sit under the integrated window controls.
        Rect::new(0, 1, view.width(), view.height().saturating_sub(1))
    } else {
        let width = view.width().saturating_sub(4).clamp(72, 132);
        let height = view.height().saturating_sub(2).clamp(20, 40);
        Rect::new(
            view.width().saturating_sub(width) / 2,
            view.height().saturating_sub(height) / 2,
            width,
            height,
        )
    };
    view.cover(rect, Style::new().fg(p.text).bg(p.panel));
    view.outline(rect, Line::thin(p.border));
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = theme::primary_style(p);
    let danger = Style::new().fg(p.error).bg(p.button);
    let accent = theme::secondary_style(p);
    let bold = Style::new().fg(p.strong).bold();
    let error_style = Style::new().fg(p.error).bold();

    let (hits, modal_list_rect, modal_editor_rect) = 'modal: {
        let Some(Modal::Scripts(state)) = ui.modal.as_mut() else {
            return;
        };
        sync_scripts_modal(app, state);
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        let mut modal_list_rect: Option<Rect> = None;
        let mut modal_editor_rect: Option<Rect> = None;

        let nodes = &app.snap.nodes;
        view.print(rect.x + 1, rect.y, " Node Scripts ", theme::title_style(p));
        let title_w = 15u16;
        let close_w = 7u16;
        let close_x = rect.right().saturating_sub(close_w + 1);
        let full_label = if state.fullscreen {
            "Collapse"
        } else {
            "Expand"
        };
        let full_w = (text_width("Collapse").max(text_width("Expand")) + 2) as u16;
        let full_x = close_x.saturating_sub(full_w + 1);
        let new_label = if state.new_open {
            "Close form"
        } else {
            "+ New script"
        };
        let new_w = (text_width("+ New script").max(text_width("Close form")) + 2) as u16;
        let new_x = rect.x + 1 + title_w;
        if rect.w >= 72 && full_x > new_x + new_w + 12 {
            draw_script_button(
                &mut hits,
                view,
                Rect::new(new_x, rect.y, new_w, 1),
                new_label,
                btn,
                ScriptsAction::ToggleNew,
                true,
            );
            let summary_x = new_x + new_w + 1;
            view.print(
                summary_x,
                rect.y,
                &TableState::clip_text(
                    &format!("{} scripts", nodes.len()),
                    full_x.saturating_sub(summary_x + 1),
                ),
                st(p.muted),
            );
        } else {
            view.print(
                rect.x + 1 + title_w,
                rect.y,
                &format!("{} scripts", nodes.len()),
                st(p.muted),
            );
        }
        draw_script_button(
            &mut hits,
            view,
            Rect::new(full_x, rect.y, full_w, 1),
            full_label,
            btn,
            ScriptsAction::ToggleFullscreen,
            true,
        );
        draw_script_button(
            &mut hits,
            view,
            Rect::new(close_x, rect.y, close_w, 1),
            "Esc",
            btn,
            ScriptsAction::Close,
            true,
        );

        let mut top_y = rect.y + 1;
        if state.new_open {
            let row = Rect::new(rect.x + 1, top_y, rect.w.saturating_sub(2), 1);
            view.print(row.x, row.y, " Name ", st(p.muted));
            let mut x = row.x + 6;
            let name_rect = Rect::new(x, row.y, 22.min(row.w.saturating_sub(60)), 1);
            let new_name_display = if state.new_name.is_empty() {
                "node name".to_string()
            } else {
                state.new_name.clone()
            };
            draw_script_field(
                view,
                name_rect,
                state,
                ScriptsInput::NewName,
                &new_name_display,
                state.new_name.is_empty(),
                p,
                ticks,
                &mut hits,
            );
            x = name_rect.right() + 2;
            let bus_label = app
                .snap
                .channels
                .get(state.new_channel as usize)
                .map(|channel| channel.name.clone())
                .unwrap_or_else(|| format!("CAN{}", state.new_channel + 1));
            let bus_text = format!(" Bus [{bus_label}] ▾ ");
            let bus_w = text_width(&bus_text) as u16;
            draw_script_button(
                &mut hits,
                view,
                Rect::new(x, row.y, bus_w, 1),
                &format!("Bus [{bus_label}] ▾"),
                btn,
                ScriptsAction::NewBusMenu,
                true,
            );
            x += bus_w + 1;
            let bind_choices = {
                let mut choices = vec![None];
                if let Some(channel) = app.snap.channels.get(state.new_channel as usize)
                    && let Some(db) = channel.dbc.as_ref()
                {
                    for node in &db.nodes {
                        choices.push(Some((state.new_channel, node.clone())));
                    }
                }
                choices
            };
            let bind_label = bind_choices
                .get(state.new_bind)
                .cloned()
                .flatten()
                .map(|(_, name)| name)
                .unwrap_or_else(|| "unbound".to_string());
            let bind_text = format!(" Bind to [{bind_label}] ▾ ");
            let bind_w = text_width(&bind_text) as u16;
            if x + bind_w + 7 <= row.right() {
                draw_script_button(
                    &mut hits,
                    view,
                    Rect::new(x, row.y, bind_w, 1),
                    &format!("Bind to [{bind_label}] ▾"),
                    btn,
                    ScriptsAction::NewBindMenu,
                    true,
                );
                x += bind_w + 1;
            }
            if x + 6 <= row.right() {
                draw_script_button(
                    &mut hits,
                    view,
                    Rect::new(x, row.y, 5, 1),
                    "Add",
                    primary,
                    ScriptsAction::AddNew,
                    true,
                );
            }
            top_y += 1;
        }

        let footer_top = rect.bottom().saturating_sub(7);
        let footer_rule_y = footer_top.saturating_sub(1);
        let body_h = footer_rule_y.saturating_sub(top_y);
        let list_w = if state.fullscreen {
            0
        } else {
            22.min(rect.w / 4).max(18)
        };
        let list = Rect::new(rect.x + 1, top_y, list_w, body_h);
        let right_x = if list_w > 0 {
            rect.x + list_w + 2
        } else {
            rect.x + 1
        };
        let right_w = rect.right().saturating_sub(right_x + 1);
        if list_w > 0 {
            modal_list_rect = Some(list);
            view.fill_bg(list, p.table_row);
            view.vline(list.right(), top_y, body_h, Line::thin(p.border_soft));
            let item_rows = (list.h / 2).max(1) as usize;
            let selected_index = state
                .selected
                .and_then(|id| nodes.iter().position(|node| node.id == id));
            state.list_scroll.set_len(nodes.len());
            state.list_scroll.set_viewport(item_rows as u16);
            if let Some(index) = selected_index {
                state.list_scroll.ensure_visible(index);
            }
            let offset = state.list_scroll.offset();
            let visible = state.list_scroll.visible_range();
            if nodes.is_empty() {
                view.print(list.x + 1, list.y, "No scripts yet.", st(p.dim));
                view.print(list.x + 1, list.y + 1, "Use + New script.", st(p.dim));
            }
            for (visible_index, node) in nodes
                .iter()
                .enumerate()
                .skip(visible.start)
                .take(visible.len())
            {
                let row = visible_index - offset;
                let y = list.y + (row * 2) as u16;
                if y + 1 >= list.bottom() {
                    break;
                }
                let row_rect = Rect::new(list.x, y, list.w.saturating_sub(1), 2);
                let selected = state.selected == Some(node.id);
                if selected {
                    view.fill_bg(row_rect, p.selection_row);
                }
                let dirty = state
                    .selected
                    .filter(|id| *id == node.id)
                    .is_some_and(|id| {
                        state
                            .drafts
                            .get(&id)
                            .is_some_and(|draft| draft != node.file_source.as_str())
                    });
                let name = if dirty {
                    format!("{} •", node.name)
                } else {
                    node.name.clone()
                };
                view.print(
                    list.x + 1,
                    y,
                    &TableState::clip_text(&name, row_rect.w.saturating_sub(2)),
                    if selected { bold } else { st(p.text) },
                );
                let bus = app
                    .snap
                    .channels
                    .get(node.channel as usize)
                    .map(|channel| channel.name.clone())
                    .unwrap_or_else(|| format!("CAN{}", node.channel + 1));
                let mut chips = bus;
                if let Some((_, attached)) = &node.attached {
                    chips.push_str(&format!(" · {attached}"));
                }
                if !node.enabled {
                    chips.push_str(" · off");
                }
                if node.running {
                    chips.push_str(" · run");
                }
                if node.errored {
                    chips.push_str(" · err");
                }
                if !node.tests.is_empty() {
                    let passed = node.tests.iter().filter(|test| test.failures == 0).count();
                    chips.push_str(&format!(" · {passed}/{}", node.tests.len()));
                }
                view.print(
                    list.x + 1,
                    y + 1,
                    &TableState::clip_text(&chips, row_rect.w.saturating_sub(2)),
                    st(if node.errored { p.error } else { p.muted }),
                );
                hits.push((row_rect, Hit::Scripts(ScriptsAction::Select(node.id))));
            }
            if state.list_scroll.can_scroll() {
                state.list_scroll.draw_scrollbar(
                    view,
                    Rect::new(list.right() - 1, list.y, 1, list.h),
                    &p.scrollbar_style(),
                );
            }
        }

        let current = state
            .selected
            .and_then(|id| nodes.iter().find(|node| node.id == id))
            .cloned();
        let draft = state
            .selected
            .and_then(|id| state.drafts.get(&id).cloned())
            .unwrap_or_default();
        let Some(current) = current else {
            view.print(
                right_x + 1,
                top_y,
                " No scripts yet. Use + New script and bind it to a DBC node.",
                st(p.dim),
            );
            break 'modal (hits, modal_list_rect, modal_editor_rect);
        };
        let id = current.id;
        let file_dirty = draft != current.file_source;
        let apply_dirty = draft != current.source;
        let checked = current.checked_source.as_deref() == Some(draft.as_str())
            && current.check_issue.is_none();
        let check_attempt =
            state.checked_drafts.get(&id).map(String::as_str) == Some(draft.as_str());
        let check_issue = if check_attempt {
            current.check_issue.clone()
        } else {
            None
        };
        let check_summary = if checked {
            current.check_summary.clone()
        } else {
            None
        };
        let active_issue = check_issue.or_else(|| {
            if !apply_dirty {
                current.issue.clone()
            } else {
                None
            }
        });
        let paused = debug_paused(state, id);
        let debug_view = state.debug_view.clone();
        let debug_line = if paused {
            debug_view.as_ref().and_then(|view| view.line)
        } else {
            None
        };
        state.editor.set_debug_line(debug_line);
        if let Some(line) = active_issue.as_ref().map(|issue| issue.line) {
            state.editor.set_issue_line(Some(line));
            state.editor.set_diagnostics(vec![Diagnostic::error(
                line,
                active_issue.as_ref().and_then(|i| i.col),
                active_issue
                    .as_ref()
                    .map(|i| i.message.clone())
                    .unwrap_or_default(),
            )]);
        } else {
            state.editor.set_issue_line(None);
            state.editor.set_diagnostics(Vec::new());
        }
        if debug_line.is_some() && debug_line != state.last_debug_line {
            if let Some(line) = debug_line {
                state.editor.reveal(line, 1);
            }
            state.last_debug_line = debug_line;
        }

        // Meta row.
        let bus = app
            .snap
            .channels
            .get(current.channel as usize)
            .map(|channel| channel.name.clone())
            .unwrap_or_else(|| format!("CAN{}", current.channel + 1));
        view.print(right_x, top_y, " Name ", st(p.muted));
        let name_rect = Rect::new(right_x + 6, top_y, 20.min(right_w.saturating_sub(40)), 1);
        draw_script_field(
            view,
            name_rect,
            state,
            ScriptsInput::Rename(id),
            &current.name,
            false,
            p,
            ticks,
            &mut hits,
        );
        let mut mx = name_rect.right() + 2;
        let bind_text = match &current.attached {
            Some((_, node)) => format!("{bus} · bound to {node}"),
            None => format!("{bus} · unbound"),
        };
        view.print(
            mx,
            top_y,
            &TableState::clip_text(
                &bind_text,
                right_w.saturating_sub(mx.saturating_sub(right_x) + 12),
            ),
            st(p.muted),
        );
        mx += text_width(&bind_text) as u16 + 2;
        let enabled_label = "Enabled";
        let enabled_w = theme::checkbox_width(enabled_label);
        if mx + enabled_w < right_x + right_w {
            let rect = Rect::new(mx, top_y, enabled_w, 1);
            theme::render_checkbox(
                view,
                rect,
                enabled_label,
                current.enabled,
                Style::new()
                    .fg(if current.enabled { p.accent } else { p.text })
                    .bg(p.panel),
                true,
            );
            hits.push((
                rect,
                Hit::Scripts(ScriptsAction::ToggleEnabled {
                    id,
                    on: !current.enabled,
                }),
            ));
        }

        // Debug bar.
        let debug_y = top_y + 1;
        let mut dx = right_x;
        if state.debug_armed {
            let steps: [(&str, ScriptsAction, bool); 7] = [
                ("Continue", ScriptsAction::DebugContinue, paused),
                ("Step", ScriptsAction::DebugStep, paused),
                ("Over", ScriptsAction::DebugStepOver, paused),
                ("Out", ScriptsAction::DebugStepOut, paused),
                ("Pause", ScriptsAction::DebugPause, !paused),
                ("Restart", ScriptsAction::Apply, !paused),
                ("Stop", ScriptsAction::DebugStop, true),
            ];
            for (label, action, enabled) in steps {
                let w = (text_width(label) + 2) as u16;
                if dx + w > right_x + right_w {
                    break;
                }
                draw_script_button(
                    &mut hits,
                    view,
                    Rect::new(dx, debug_y, w, 1),
                    label,
                    if label == "Continue" || label == "Restart" {
                        primary
                    } else {
                        btn
                    },
                    action,
                    enabled,
                );
                dx += w + 1;
            }
        } else {
            let enabled = current.enabled && !apply_dirty;
            let label = "Debug";
            let w = 7u16;
            draw_script_button(
                &mut hits,
                view,
                Rect::new(dx, debug_y, w, 1),
                label,
                primary,
                ScriptsAction::DebugArm,
                enabled,
            );
            dx += w + 1;
        }
        let debug_status = if !state.debug_error.is_empty() {
            state.debug_error.clone()
        } else if paused {
            format!(
                "Paused at line {}{}. Continue, Step/Over/Out or Stop.",
                debug_line.unwrap_or(0),
                debug_view
                    .as_ref()
                    .and_then(|view| view.function.as_ref())
                    .map(|name| format!(" in {name}"))
                    .unwrap_or_default()
            )
        } else if state.debug_armed {
            "Armed — waiting for a breakpoint. Start or restart the measurement.".to_string()
        } else if !current.enabled {
            "Enable the script to debug it.".to_string()
        } else if apply_dirty {
            "Apply changes before debugging.".to_string()
        } else {
            "Debug pauses at breakpoints.".to_string()
        };
        let help_w = 3u16;
        let help_x = right_x + right_w.saturating_sub(help_w);
        let wrap_w = 6u16;
        let wrap_x = help_x.saturating_sub(wrap_w + 1);
        let status_end = if help_x > dx + 4 {
            wrap_x
        } else {
            right_x + right_w
        };
        if dx + 5 < status_end {
            view.print(
                dx + 1,
                debug_y,
                &TableState::clip_text(&debug_status, status_end.saturating_sub(dx + 2)),
                if state.debug_error.is_empty() {
                    st(p.muted)
                } else {
                    error_style
                },
            );
        }
        if wrap_x > dx + 4 {
            draw_script_button(
                &mut hits,
                view,
                Rect::new(wrap_x, debug_y, wrap_w, 1),
                "Wrap",
                if state.editor.options().soft_wrap {
                    accent
                } else {
                    btn
                },
                ScriptsAction::ToggleWrap,
                true,
            );
        }
        if help_x > dx + 4 {
            draw_script_button(
                &mut hits,
                view,
                Rect::new(help_x, debug_y, help_w, 1),
                "?",
                accent,
                ScriptsAction::ToggleHelp,
                true,
            );
        }

        // Editor.
        let editor_top = debug_y + 1;
        let editor_bottom = footer_rule_y;
        let editor_rect = Rect::new(
            right_x,
            editor_top,
            right_w,
            editor_bottom.saturating_sub(editor_top),
        );
        modal_editor_rect = Some(editor_rect);
        // 从当前 ThemePalette 派生编辑器样式，使编辑器背景/语法/弹层随主题切换。
        let editor_style = CodeEditorStyle::from_theme(theme::theme());
        state
            .editor
            .render(view, editor_rect, &language, &editor_style, ticks);

        // Bottom action / status area.
        form::footer_rule(view, rect, footer_rule_y, p);
        let actions_y = footer_top;
        let mut ax = right_x;
        let buttons1: [(&str, ScriptsAction, bool, bool); 6] = [
            ("Check", ScriptsAction::Check, !paused, false),
            (
                "Apply",
                ScriptsAction::Apply,
                !paused && checked && apply_dirty && current.file_path.is_some(),
                true,
            ),
            ("Revert", ScriptsAction::Revert, file_dirty, false),
            ("Template", ScriptsAction::Template, !paused, false),
            ("Load…", ScriptsAction::Load, !paused, false),
            ("Remove", ScriptsAction::RemoveAsk(id), !paused, false),
        ];
        for (label, action, enabled, is_primary) in buttons1 {
            let w = (text_width(label) + 2) as u16;
            if ax + w > right_x + right_w {
                break;
            }
            draw_script_button(
                &mut hits,
                view,
                Rect::new(ax, actions_y, w, 1),
                label,
                if is_primary {
                    primary
                } else if label == "Remove" {
                    danger
                } else {
                    btn
                },
                action,
                enabled,
            );
            ax += w + 1;
        }
        let actions2_y = actions_y + 1;
        let mut sx = right_x;
        for (label, action, enabled) in [
            (
                "Save",
                ScriptsAction::Save,
                current.file_path.is_some() && file_dirty && !paused,
            ),
            ("Save As…", ScriptsAction::SaveAs, !paused),
        ] {
            let w = (text_width(label) + 2) as u16;
            if sx + w > right_x + right_w {
                break;
            }
            draw_script_button(
                &mut hits,
                view,
                Rect::new(sx, actions2_y, w, 1),
                label,
                btn,
                action,
                enabled,
            );
            sx += w + 1;
        }
        let path_text = current
            .file_path
            .clone()
            .filter(|path| !path.trim().is_empty())
            .unwrap_or_else(|| "No file linked".to_string());
        if sx + 4 < right_x + right_w {
            view.print(
                sx + 1,
                actions2_y,
                &TableState::clip_text(&path_text, right_x + right_w - sx - 2),
                st(p.muted),
            );
        }

        let state_y = actions2_y + 1;
        let mut state_text = String::new();
        if current
            .file_path
            .as_deref()
            .is_none_or(|path| path.trim().is_empty())
        {
            state_text.push_str("No .rxcan linked — use Save As");
        } else if file_dirty {
            state_text.push_str("File not saved");
        } else {
            state_text.push_str("File saved");
        }
        state_text.push_str(if checked {
            " · Checked"
        } else {
            " · Not checked"
        });
        state_text.push_str(if apply_dirty {
            " · Not applied"
        } else {
            " · Applied"
        });
        if let Some(summary) = &check_summary {
            let sends = if summary.sends.is_empty() {
                "—".to_string()
            } else {
                summary
                    .sends
                    .iter()
                    .map(|(id, ext)| format!("{id:#x}{}", if *ext { " ext" } else { "" }))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let receives = if summary.receives.is_empty() {
                "—".to_string()
            } else {
                summary
                    .receives
                    .iter()
                    .map(|(id, ext)| format!("{id:#x}{}", if *ext { " ext" } else { "" }))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            state_text.push_str(&format!(
                " · {} handlers · sends {sends} · receives {receives}",
                summary.handlers
            ));
        }
        view.print(
            right_x,
            state_y,
            &TableState::clip_text(&state_text, right_w),
            st(p.muted),
        );

        let issue_y = state_y + 1;
        if !state.error.is_empty() {
            view.print(
                right_x,
                issue_y,
                &TableState::clip_text(&format!(" error: {}", state.error), right_w),
                error_style,
            );
        } else if let Some(issue) = &active_issue {
            let col = issue.col.map(|col| format!(":{col}")).unwrap_or_default();
            let text = format!(
                " line {}{col}: {}  [click to jump]",
                issue.line, issue.message
            );
            let rect = Rect::new(right_x, issue_y, right_w, 1);
            view.print(
                right_x,
                issue_y,
                &TableState::clip_text(&text, right_w),
                error_style,
            );
            hits.push((rect, Hit::Scripts(ScriptsAction::JumpLine(issue.line))));
        } else if let Some(summary) = &check_summary
            && let Some(line) = summary.lines.first()
        {
            view.print(
                right_x,
                issue_y,
                &TableState::clip_text(line, right_w),
                st(p.muted),
            );
        } else if !apply_dirty && current.issue.is_none() {
            view.print(
                right_x,
                issue_y,
                &TableState::clip_text(" Scripts use a C-like language.", right_w),
                st(p.dim),
            );
        }

        let info_y = issue_y + 1;
        let info_h = rect.bottom().saturating_sub(1).saturating_sub(info_y);
        if paused && let Some(view_data) = &debug_view {
            let mut y = info_y;
            let stack = if view_data.stack.is_empty() {
                "—".to_string()
            } else {
                view_data
                    .stack
                    .iter()
                    .rev()
                    .map(|frame| format!("{} line {}", frame.function, frame.line))
                    .collect::<Vec<_>>()
                    .join(" ← ")
            };
            view.print(
                right_x,
                y,
                &TableState::clip_text(&format!(" Call stack: {stack}"), right_w),
                st(p.text),
            );
            y += 1;
            let locals = if view_data.locals.is_empty() {
                "—".to_string()
            } else {
                view_data
                    .locals
                    .iter()
                    .map(|value| format!("{}={}", value.name, value.value))
                    .collect::<Vec<_>>()
                    .join("  ")
            };
            if y < info_y + info_h {
                view.print(
                    right_x,
                    y,
                    &TableState::clip_text(&format!(" Locals: {locals}"), right_w),
                    st(p.text),
                );
            }
            y += 1;
            let globals = if view_data.globals.is_empty() {
                "—".to_string()
            } else {
                view_data
                    .globals
                    .iter()
                    .map(|value| format!("{}={}", value.name, value.value))
                    .collect::<Vec<_>>()
                    .join("  ")
            };
            if y < info_y + info_h {
                view.print(
                    right_x,
                    y,
                    &TableState::clip_text(&format!(" Globals: {globals}"), right_w),
                    st(p.text),
                );
            }
        } else if !current.tests.is_empty() {
            let failed = current
                .tests
                .iter()
                .filter(|test| test.failures > 0)
                .count();
            view.print(
                right_x,
                info_y,
                &TableState::clip_text(
                    &format!(
                        " Tests: {}/{} passed{}",
                        current.tests.len() - failed,
                        current.tests.len(),
                        if failed > 0 {
                            format!(" · {failed} failed")
                        } else {
                            String::new()
                        }
                    ),
                    right_w,
                ),
                if failed > 0 {
                    error_style
                } else {
                    st(p.accent)
                },
            );
            for (y, test) in
                (info_y + 1..).zip(current.tests.iter().take(info_h.saturating_sub(1) as usize))
            {
                if y >= info_y + info_h {
                    break;
                }
                let line = if test.failures > 0 {
                    let (line_no, time) = test.location();
                    let detail = test
                        .failure
                        .as_ref()
                        .map(|failure| format!(" — {}", failure.message))
                        .unwrap_or_default();
                    format!(
                        " FAIL {}  ({}/{} failed, line {}, {:.3} s){}",
                        test.name, test.failures, test.runs, line_no, time, detail
                    )
                } else {
                    format!(
                        " PASS {}  ({} run{}, line {}, {:.3} s)",
                        test.name,
                        test.runs,
                        if test.runs == 1 { "" } else { "s" },
                        test.line,
                        test.time_s
                    )
                };
                view.print(
                    right_x,
                    y,
                    &TableState::clip_text(&line, right_w),
                    if test.failures > 0 {
                        error_style
                    } else {
                        st(p.text)
                    },
                );
                let jump = test.jump_line();
                if jump > 0 {
                    hits.push((
                        Rect::new(right_x, y, right_w, 1),
                        Hit::Scripts(ScriptsAction::JumpLine(jump)),
                    ));
                }
            }
        } else if current.log.is_empty() {
            view.print(
                right_x,
                info_y,
                &TableState::clip_text(
                    " No output yet; print() and runtime errors appear here.",
                    right_w,
                ),
                st(p.dim),
            );
        } else {
            let start = current.log.len().saturating_sub(info_h as usize);
            for (row, line) in current.log[start..].iter().enumerate() {
                let y = info_y + row as u16;
                if y >= info_y + info_h {
                    break;
                }
                view.print(
                    right_x,
                    y,
                    &TableState::clip_text(line, right_w),
                    if current.errored {
                        error_style
                    } else {
                        st(p.text)
                    },
                );
            }
        }

        // Overlays: remove confirmation and help.
        if let Some(confirm_id) = state.confirm_remove {
            let box_w = (rect.w.saturating_sub(8)).clamp(32, 56);
            let box_h = 6u16.min(rect.h);
            let box_rect = Rect::new(
                rect.x + rect.w.saturating_sub(box_w) / 2,
                rect.y + rect.h.saturating_sub(box_h) / 2,
                box_w,
                box_h,
            );
            view.cover(box_rect, Style::new().fg(p.text).bg(p.panel));
            view.outline(box_rect, Line::thin(p.error));
            let name = nodes
                .iter()
                .find(|node| node.id == confirm_id)
                .map(|node| node.name.clone())
                .unwrap_or_else(|| "script".to_string());
            view.print(
                box_rect.x + 1,
                box_rect.y,
                &format!(" Remove {name}? "),
                bold,
            );
            view.print(
                box_rect.x + 2,
                box_rect.y + 2,
                &TableState::clip_text(
                    "The script node and its .rxcan link are removed from the project.",
                    box_rect.w.saturating_sub(4),
                ),
                st(p.muted),
            );
            let y = box_rect.y + box_rect.h.saturating_sub(2);
            draw_script_button(
                &mut hits,
                view,
                Rect::new(box_rect.x + box_rect.w.saturating_sub(20), y, 9, 1),
                "Remove",
                Style::new().fg(p.background).bg(p.error).bold(),
                ScriptsAction::RemoveConfirm(confirm_id),
                true,
            );
            draw_script_button(
                &mut hits,
                view,
                Rect::new(box_rect.x + box_rect.w.saturating_sub(10), y, 8, 1),
                "Cancel",
                btn,
                ScriptsAction::RemoveCancel,
                true,
            );
        }
        if state.help_open {
            let box_w = (rect.w.saturating_sub(8)).clamp(44, 86);
            let box_h = 12u16.min(rect.h.saturating_sub(4)).max(8);
            let box_rect = Rect::new(
                rect.x + rect.w.saturating_sub(box_w) / 2,
                rect.y + rect.h.saturating_sub(box_h) / 2,
                box_w,
                box_h,
            );
            view.cover(box_rect, Style::new().fg(p.text).bg(p.popup));
            view.outline(box_rect, Line::thin(p.accent));
            view.print(
                box_rect.x + 1,
                box_rect.y,
                " Editor help ",
                Style::new().fg(p.strong).bg(p.popup).bold(),
            );
            let help_text = "Scripts use a C-like language. Check only compiles and reports diagnostics; Apply installs a checked draft into the node and restarts it during a measurement. Save and Save As only write the linked .rxcan file, without applying. Load links an existing file without applying; Enabled is a separate runtime switch. Known functions show their arguments. Brackets and quotes pair automatically. Ctrl+F search, Alt+R toggles regex, Ctrl+D adds the next occurrence cursor, Alt+Click toggles a cursor, and Wrap toggles soft wrap. Debug pauses the node so locals and the call stack can be inspected; Step enters calls, Over skips them, and Out returns to the caller.";
            let width = box_rect.w.saturating_sub(4);
            for (y, line) in (box_rect.y + 2..).zip(canvat::wrap_text(help_text, width)) {
                if y + 1 >= box_rect.bottom() {
                    break;
                }
                view.print(
                    box_rect.x + 2,
                    y,
                    &TableState::clip_text(&line, width),
                    st(p.text),
                );
            }
            draw_script_button(
                &mut hits,
                view,
                Rect::new(
                    box_rect.right().saturating_sub(6),
                    box_rect.bottom().saturating_sub(2),
                    5,
                    1,
                ),
                "Esc",
                btn,
                ScriptsAction::ToggleHelp,
                true,
            );
        }
        (hits, modal_list_rect, modal_editor_rect)
    };
    ui.hits.extend(hits);
    ui.modal_list = modal_list_rect;
    ui.modal_editor = modal_editor_rect;
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvat::CodeLanguage;

    #[test]
    fn scripts_editor_follows_active_theme_palette() {
        let dir =
            std::env::temp_dir().join(format!("roxy_can_script_theme_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_project_path(&project);
        native.ui.modal = Some(Modal::Scripts(Box::new(ScriptsModal::new())));
        let previous = theme::active_theme();
        for mode in [
            theme::UiTheme::Roxy,
            theme::UiTheme::Orange,
            theme::UiTheme::Dark,
        ] {
            theme::set_theme(mode);
            let mut buffer = canvat::Buffer::new(112, 40);
            {
                let mut view = buffer.view();
                crate::native::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            let editor_rect = native.ui.modal_editor.expect("script editor rect");
            let cell = buffer.cell(
                editor_rect.x + editor_rect.w.saturating_sub(1),
                editor_rect.y + editor_rect.h.saturating_sub(1),
            );
            assert_eq!(
                cell.style.bg,
                theme::palette().background,
                "{mode:?} editor background follows the active ThemePalette"
            );
        }
        theme::set_theme(previous);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scripts_completion_popup_wheel_scrolls_candidates_without_moving_selection() {
        let dir = std::env::temp_dir().join(format!(
            "roxy_can_script_completion_wheel_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_project_path(&project);
        native.ui.modal = Some(Modal::Scripts(Box::new(ScriptsModal::new())));
        let render = |native: &mut NativeApp, editor_rect: Rect| -> Vec<String> {
            let mut buffer = canvat::Buffer::new(120, 40);
            {
                let mut view = buffer.view();
                crate::native::draw::draw_ui(&native.session, &mut native.ui, &mut view);
            }
            (editor_rect.y..editor_rect.bottom())
                .map(|y| {
                    (editor_rect.x..editor_rect.right())
                        .map(|x| buffer.cell(x, y).ch)
                        .collect::<String>()
                })
                .collect()
        };
        let mut initial = canvat::Buffer::new(120, 40);
        {
            let mut view = initial.view();
            crate::native::draw::draw_ui(&native.session, &mut native.ui, &mut view);
        }
        let editor_rect = native.ui.modal_editor.expect("script editor rect");
        {
            let Some(Modal::Scripts(state)) = native.ui.modal.as_mut() else {
                panic!("scripts modal open");
            };
            state.editor.set_text("let x = \n", true);
            state.editor.set_cursor_index("let x = ".len());
            state.list_scroll.set_len(20);
            state.list_scroll.set_viewport(5);
        }
        native.handle_scripts_key(KeyEvent {
            key: Key::Char('/'),
            ctrl: false,
            alt: true,
            shift: false,
        });
        let (item_count, selected) = {
            let Some(Modal::Scripts(state)) = native.ui.modal.as_ref() else {
                panic!("scripts modal open");
            };
            let items = state
                .editor
                .completion_items()
                .expect("explicit completion popup");
            (
                items.len(),
                state.editor.completion_selected().expect("selection"),
            )
        };
        assert!(
            item_count > canvat::COMPLETION_MAX_ROWS as usize,
            "need more candidates than one popup page: {item_count}"
        );
        let before = render(&mut native, editor_rect);
        let anchor = {
            let Some(Modal::Scripts(state)) = native.ui.modal.as_ref() else {
                panic!("scripts modal open");
            };
            state.editor.cursor_rect(editor_rect)
        };
        let wheel = MouseEvent {
            x: anchor.x + 1,
            y: anchor.bottom(),
            x_frac: 0,
            y_frac: 0,
            kind: MouseKind::ScrollDown,
            clicks: 0,
            ctrl: false,
            alt: false,
            shift: false,
            wheel_x: 0,
            wheel_y: 0,
        };
        native.handle_scripts_mouse(wheel);
        {
            let Some(Modal::Scripts(state)) = native.ui.modal.as_ref() else {
                panic!("scripts modal open");
            };
            assert_eq!(
                state.editor.completion_selected(),
                Some(selected),
                "wheel over the completion popup keeps the selected item"
            );
            assert!(state.editor.completion_items().is_some());
            assert_eq!(
                state.list_scroll.offset(),
                0,
                "wheel over the editor does not scroll the script list"
            );
        }
        let after = render(&mut native, editor_rect);
        assert_ne!(
            before, after,
            "wheel scrolls the visible completion candidate window"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn on_message_completion_uses_selected_nodes_channel_database() {
        let dir =
            std::env::temp_dir().join(format!("roxy_can_script_completion_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let project = crate::sample_project::write_sample_project(&dir).expect("sample project");
        let mut native = NativeApp::new();
        native.session = crate::app::App::headless();
        native.ensure_windows();
        native.open_project_path(&project);
        let node = native
            .session
            .snap
            .nodes
            .iter()
            .find(|node| node.channel == 0)
            .expect("sample script node on CAN1");
        let language = scripts_language(&native.session, Some(node.id));
        let text = "on message Eng";
        let result = language
            .completions(&canvat::CompletionContext {
                text,
                caret: text.chars().count(),
                explicit: false,
            })
            .expect("message completions");
        assert!(
            result.items.iter().any(|item| item.label == "EngineStatus"),
            "channel DBC messages are offered: {:?}",
            result
                .items
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
