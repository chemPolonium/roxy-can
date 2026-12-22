//! Replay setup window: sources, recordings, analyze, channel map and the
//! replay playback controls (Play for / Go / progress track).

use std::path::Path;

use canvat::{
    BarOrientation, BarStyle, Fill, Key, KeyEvent, Line, MouseButton, MouseEvent, MouseKind, Rect,
    ScrollState, Style, TableState, TextInputOptions, TextInputState, View, text_width,
};

use super::app::{Hit, Modal, NativeApp, Ui};
use super::theme::{Palette, st};
use crate::app::App as Session;
use crate::bus::{BusCommand, ReplayAnalysisView};
use crate::replay_map::{LogBusKind, ReplayMap, ReplayTarget};

#[derive(Clone, Debug)]
pub(super) enum ReplayAction {
    Close,
    AddFile,
    AddFolder,
    FocusFolder,
    Refresh,
    Analyze,
    RemoveSource(String, bool),
    Pick(String),
    ToggleGenerators(bool),
    MapCycle(LogBusKind, u8),
}

#[derive(Clone, Debug)]
pub(super) enum ReplayBarAction {
    Setup,
    CyclePlayFor,
    PlayFor,
    FocusTo,
    PlayTo,
    TrackSeek,
    PrevTrigger,
    NextTrigger,
}

pub(super) struct ReplayModal {
    pub folder_input: TextInputState,
    pub folder_active: bool,
    pub error: String,
    pub sources_scroll: ScrollState,
    pub recordings_scroll: ScrollState,
    pub channels_scroll: ScrollState,
    pub sources_rect: Option<Rect>,
    pub recordings_rect: Option<Rect>,
    pub channels_rect: Option<Rect>,
}

impl ReplayModal {
    pub(super) fn new() -> Self {
        Self {
            folder_input: TextInputState::new(),
            folder_active: false,
            error: String::new(),
            sources_scroll: ScrollState::new(),
            recordings_scroll: ScrollState::new(),
            channels_scroll: ScrollState::new(),
            sources_rect: None,
            recordings_rect: None,
            channels_rect: None,
        }
    }
}

fn path_key(path: &str) -> String {
    path.replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

pub(super) fn same_path(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && path_key(a) == path_key(b)
}

fn kind_title(kind: LogBusKind) -> &'static str {
    match kind {
        LogBusKind::Can => "CAN",
        LogBusKind::Fr => "FlexRay",
        LogBusKind::Eth => "Ethernet",
    }
}

fn cluster_of(session: &Session, kind: LogBusKind, bus: u8) -> Option<u32> {
    match kind {
        LogBusKind::Can => session.snap.cluster_ids.can.get(bus as usize).copied(),
        LogBusKind::Fr => session.snap.cluster_ids.fr.get(&bus).copied(),
        LogBusKind::Eth => session.snap.cluster_ids.eth.get(&bus).copied(),
    }
}

fn bus_of_cluster(session: &Session, kind: LogBusKind, cluster: u32) -> Option<u8> {
    match kind {
        LogBusKind::Can => session
            .snap
            .cluster_ids
            .can
            .iter()
            .position(|id| *id == cluster)
            .map(|index| index as u8),
        LogBusKind::Fr => session
            .snap
            .cluster_ids
            .fr
            .iter()
            .find(|(_, id)| **id == cluster)
            .map(|(bus, _)| *bus),
        LogBusKind::Eth => session
            .snap
            .cluster_ids
            .eth
            .iter()
            .find(|(_, id)| **id == cluster)
            .map(|(bus, _)| *bus),
    }
}

fn replay_target_bus(session: &Session, map: &ReplayMap, kind: LogBusKind, raw: u8) -> Option<u8> {
    let cluster = match map.target(kind, raw) {
        ReplayTarget::Same => cluster_of(session, kind, raw),
        ReplayTarget::Drop => None,
        ReplayTarget::Cluster(cluster) => Some(cluster.0),
    }?;
    bus_of_cluster(session, kind, cluster)
}

fn bus_choices(session: &Session, kind: LogBusKind) -> Vec<(u8, String)> {
    let mut out = Vec::new();
    match kind {
        LogBusKind::Can => {
            for (index, channel) in session.snap.channels.iter().enumerate() {
                out.push((index as u8, channel.name.clone()));
            }
        }
        LogBusKind::Fr => {
            for bus in session.fr_buses.keys() {
                out.push((*bus, session.fr_bus_name(*bus)));
            }
        }
        LogBusKind::Eth => {
            for bus in session.eth_buses.keys() {
                out.push((*bus, session.eth_bus_label(*bus)));
            }
        }
    }
    out
}

fn bus_display(session: &Session, kind: LogBusKind, index: u8) -> String {
    match kind {
        LogBusKind::Can => session
            .snap
            .channels
            .get(index as usize)
            .map(|channel| channel.name.clone())
            .unwrap_or_else(|| format!("CAN{}", index + 1)),
        LogBusKind::Fr => session.fr_bus_name(index),
        LogBusKind::Eth => session.eth_bus_label(index),
    }
}

pub(super) struct ReplayRowView {
    pub kind: LogBusKind,
    pub raw: u8,
    pub count: u64,
    pub target: Option<u8>,
    pub configured: bool,
    pub target_kind: ReplayTarget,
}

pub(super) fn replay_rows(session: &Session) -> Vec<ReplayRowView> {
    let analysis = session
        .snap
        .replay_analysis
        .as_ref()
        .filter(|analysis| same_path(&analysis.path, &session.log_path));
    let collect = |kind: LogBusKind, census: &[(u8, u64)], analysis: Option<&[(u8, u64)]>| {
        let mut rows: std::collections::BTreeMap<u8, u64> = census.iter().copied().collect();
        if let Some(analysis) = analysis {
            for &(raw, count) in analysis {
                let entry = rows.entry(raw).or_insert(0);
                *entry = (*entry).max(count);
            }
        }
        for (raw, _) in session.snap.replay_map.configured(kind) {
            rows.entry(raw).or_insert(0);
        }
        rows.into_iter()
            .map(|(raw, count)| {
                let target_kind = session.snap.replay_map.target(kind, raw);
                ReplayRowView {
                    kind,
                    raw,
                    count,
                    target: replay_target_bus(session, &session.snap.replay_map, kind, raw),
                    configured: !matches!(target_kind, ReplayTarget::Same),
                    target_kind,
                }
            })
            .collect::<Vec<_>>()
    };
    let mut rows = Vec::new();
    rows.extend(collect(
        LogBusKind::Can,
        &session.snap.replay_census_can,
        analysis.map(|a| a.can.as_slice()),
    ));
    rows.extend(collect(
        LogBusKind::Fr,
        &session.snap.replay_census_fr,
        analysis.map(|a| a.fr.as_slice()),
    ));
    rows.extend(collect(
        LogBusKind::Eth,
        &session.snap.replay_census_eth,
        analysis.map(|a| a.eth.as_slice()),
    ));
    rows
}

fn analysis_line(analysis: &ReplayAnalysisView) -> String {
    let duration = analysis
        .duration_us
        .map(|us| format!("{:.2} s", us as f64 / 1e6))
        .unwrap_or_else(|| "duration unknown".into());
    format!(
        "{duration} · {} frames · {} CAN / {} FR / {} ETH channels",
        analysis.frames,
        analysis.can.len(),
        analysis.fr.len(),
        analysis.eth.len()
    )
}

fn format_modified(ms: u64) -> String {
    if ms == 0 {
        return "—".to_string();
    }
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".to_string())
}

fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

impl NativeApp {
    fn replay_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
            state.error = message.clone();
        }
        self.session.fail(message);
    }

    pub(super) fn open_replay_setup_modal(&mut self) {
        self.ui.modal = Some(Modal::ReplaySetup(Box::new(ReplayModal::new())));
        self.ui.close_menu();
        self.ui.picker = None;
        self.ui.active_input = None;
        self.ui.replay_to_active = false;
    }

    pub(super) fn handle_replay_key(&mut self, ev: KeyEvent) {
        let ticks = self.ui.ticks;
        let folder_active = matches!(
            &self.ui.modal,
            Some(Modal::ReplaySetup(state)) if state.folder_active
        );
        if folder_active {
            match ev.key {
                Key::Esc => {
                    if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                        state.folder_active = false;
                        state.error.clear();
                    }
                }
                Key::Enter => self.execute_replay_action(ReplayAction::AddFolder),
                Key::Tab => {
                    if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                        state.folder_active = false;
                    }
                }
                _ => {
                    if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut()
                        && state.folder_input.handle_key(ev, ticks)
                    {
                        state.error.clear();
                    }
                }
            }
            return;
        }
        if ev.key == Key::Esc {
            self.execute_replay_action(ReplayAction::Close);
        }
    }

    pub(super) fn handle_replay_mouse(&mut self, m: MouseEvent) {
        if matches!(
            m.kind,
            MouseKind::ScrollUp
                | MouseKind::ScrollDown
                | MouseKind::ScrollLeft
                | MouseKind::ScrollRight
        ) {
            let delta = match m.kind {
                MouseKind::ScrollUp | MouseKind::ScrollLeft => -3,
                _ => 3,
            };
            if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                let rect = if state
                    .sources_rect
                    .is_some_and(|rect| rect.contains(m.x, m.y))
                {
                    Some(&mut state.sources_scroll)
                } else if state
                    .channels_rect
                    .is_some_and(|rect| rect.contains(m.x, m.y))
                {
                    Some(&mut state.channels_scroll)
                } else if state
                    .recordings_rect
                    .is_some_and(|rect| rect.contains(m.x, m.y))
                {
                    Some(&mut state.recordings_scroll)
                } else {
                    None
                };
                if let Some(scroll) = rect {
                    scroll.scroll_by(delta);
                }
            }
            return;
        }
        if let MouseKind::Down(button) = m.kind {
            let hit = self
                .ui
                .hits
                .iter()
                .skip(self.ui.overlay_hit_start)
                .rev()
                .find(|(rect, _)| rect.contains(m.x, m.y))
                .map(|(_, hit)| hit.clone());
            if button == MouseButton::Left {
                match hit {
                    Some(Hit::Replay(action)) => self.execute_replay_action(action),
                    _ => {
                        if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                            state.folder_active = false;
                        }
                    }
                }
            }
        }
    }

    pub(super) fn execute_replay_action(&mut self, action: ReplayAction) {
        match action {
            ReplayAction::Close => {
                self.ui.modal = None;
            }
            ReplayAction::AddFile => {
                let filters = [
                    (
                        "Recordings (*.asc *.blf *.pcap *.pcapng)",
                        "*.asc;*.blf;*.pcap;*.pcapng",
                    ),
                    ("ASC (*.asc)", "*.asc"),
                    ("BLF (*.blf)", "*.blf"),
                    ("PCAP (*.pcap *.pcapng)", "*.pcap;*.pcapng"),
                ];
                let Some(path) = NativeApp::pick_open_path_owner(
                    self.ui.window_handle,
                    "Add replay recording",
                    filters.to_vec(),
                ) else {
                    return;
                };
                match self
                    .session
                    .add_replay_file(path.to_string_lossy().into_owned())
                {
                    Ok(count) => {
                        if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                            state.error.clear();
                        }
                        self.session.status = format!("replay source added · {count} recording(s)");
                    }
                    Err(error) => self.replay_error(error),
                }
            }
            ReplayAction::AddFolder => {
                let path = match &self.ui.modal {
                    Some(Modal::ReplaySetup(state)) => state.folder_input.text().trim().to_string(),
                    _ => return,
                };
                if path.is_empty() {
                    self.replay_error("enter a folder path first");
                    return;
                }
                match self.session.add_replay_folder(path) {
                    Ok(count) => {
                        if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                            state.folder_input.set_text("");
                            state.folder_active = false;
                            state.error.clear();
                        }
                        self.session.status = format!("replay folder added · {count} recording(s)");
                    }
                    Err(error) => self.replay_error(error),
                }
            }
            ReplayAction::FocusFolder => {
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.folder_active = true;
                    state.error.clear();
                }
            }
            ReplayAction::Refresh => {
                self.session.refresh_replay_sources();
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
                self.session.status =
                    format!("{} replay recording(s)", self.session.replay_scan.len());
            }
            ReplayAction::Analyze => {
                if self.session.log_path.trim().is_empty() {
                    self.replay_error("select a recording first");
                    return;
                }
                if self.session.snap.replay_analyzing {
                    self.replay_error("the selected recording is being analyzed");
                    return;
                }
                self.session.send(BusCommand::AnalyzeReplay {
                    path: self.session.log_path.clone(),
                });
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            ReplayAction::RemoveSource(path, folder) => {
                self.session.remove_replay_source(&path, folder);
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            ReplayAction::Pick(path) => {
                if same_path(&self.session.log_path, &path) {
                    if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                        state.error.clear();
                    }
                    return;
                }
                self.open_recording_path(Path::new(&path), false);
                let loaded = same_path(&self.session.log_path, &path)
                    && !self.session.status.contains("failed");
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    if loaded {
                        state.error.clear();
                    } else {
                        state.error = self.session.status.clone();
                    }
                }
            }
            ReplayAction::ToggleGenerators(on) => {
                if self.session.snap.measuring {
                    self.replay_error("stop the measurement before changing generator injection");
                    return;
                }
                self.session.replay_generators = on;
                self.session.send(BusCommand::SetReplayGenerators { on });
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            ReplayAction::MapCycle(kind, raw) => {
                let rows = replay_rows(&self.session);
                if !rows.iter().any(|row| row.kind == kind && row.raw == raw) {
                    return;
                }
                let choices = bus_choices(&self.session, kind);
                let mut map = self.session.snap.replay_map.clone();
                let current = map.target(kind, raw);
                enum Choice {
                    Same,
                    Bus(u8),
                    Drop,
                }
                let mut list: Vec<Choice> = vec![Choice::Same];
                list.extend(choices.iter().map(|(bus, _)| Choice::Bus(*bus)));
                list.push(Choice::Drop);
                let position = list
                    .iter()
                    .position(|choice| match (choice, current) {
                        (Choice::Same, ReplayTarget::Same) => true,
                        (Choice::Drop, ReplayTarget::Drop) => true,
                        (Choice::Bus(bus), ReplayTarget::Cluster(cluster)) => {
                            cluster_of(&self.session, kind, *bus) == Some(cluster.0)
                        }
                        _ => false,
                    })
                    .unwrap_or(0);
                match &list[(position + 1) % list.len()] {
                    Choice::Same => map.forget(kind, raw),
                    Choice::Drop => map.set(kind, raw, None),
                    Choice::Bus(bus) => {
                        let Some(cluster) = cluster_of(&self.session, kind, *bus) else {
                            self.replay_error(format!(
                                "{} has no cluster for channel mapping",
                                bus_display(&self.session, kind, *bus)
                            ));
                            return;
                        };
                        map.set(kind, raw, Some(crate::model::ClusterId(cluster)));
                    }
                }
                self.session.send(BusCommand::SetReplayMap(map));
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
        }
    }

    /// Starts Replay playback for Play for / To when nothing is running yet.
    /// Both commands are queued in order, so the threaded core sees Start
    /// before the play target without waiting for an intermediate snapshot.
    fn ensure_replay_started(&mut self) -> bool {
        if self.session.snap.measuring {
            return true;
        }
        let path = if self.session.log_path.trim().is_empty() {
            self.session.snap.last_record.clone()
        } else {
            self.session.log_path.clone()
        };
        if path.trim().is_empty() || !Path::new(&path).is_file() {
            self.session
                .fail("replay needs a log; choose a recording first");
            return false;
        }
        if self.session.snap.run_mode != crate::app::Mode::Replay {
            self.session
                .send(BusCommand::SetRunMode(crate::app::Mode::Replay));
            self.session.status = "replay mode".to_string();
        }
        self.session.replay();
        self.ui.rate_window.clear();
        true
    }

    pub(super) fn handle_replay_bar_action(&mut self, action: ReplayBarAction, fx: f32) {
        match action {
            ReplayBarAction::Setup => self.open_replay_setup_modal(),
            ReplayBarAction::CyclePlayFor => {
                const CHOICES: [u64; 9] = [
                    10_000, 50_000, 100_000, 500_000, 1_000_000, 5_000_000, 10_000_000, 30_000_000,
                    60_000_000,
                ];
                let index = CHOICES
                    .iter()
                    .position(|us| *us == self.ui.replay_play_for_us)
                    .unwrap_or(4);
                self.ui.replay_play_for_us = CHOICES[(index + 1) % CHOICES.len()];
            }
            ReplayBarAction::PlayFor => {
                let duration = self.ui.replay_play_for_us;
                if self.ensure_replay_started() {
                    self.session.send(BusCommand::ReplayPlayFor {
                        duration_us: duration,
                    });
                }
            }
            ReplayBarAction::FocusTo => {
                if let Some(Modal::ReplaySetup(_)) = self.ui.modal {
                    self.ui.modal = None;
                }
                self.ui.replay_to_active = true;
                self.ui.replay_to_error.clear();
            }
            ReplayBarAction::PlayTo => {
                let text = self.ui.replay_to.text().trim().to_string();
                let seconds = text.parse::<f64>().ok().filter(|value| value.is_finite());
                let Some(seconds) = seconds else {
                    self.ui.replay_to_error = "enter a finite time in seconds".into();
                    return;
                };
                if seconds < 0.0 {
                    self.ui.replay_to_error = "time must be non-negative".into();
                    return;
                }
                self.ui.replay_to_error.clear();
                self.ui.replay_to_active = false;
                self.play_replay_to_us((seconds * 1e6).round() as u64);
            }
            ReplayBarAction::TrackSeek => {
                if let Some((rect, pos_us, total_us)) = self.ui.replay_track
                    && total_us > 0
                    && rect.w > 0
                {
                    let frac = ((fx - rect.x as f32) / rect.w as f32).clamp(0.0, 1.0);
                    let target = (frac as f64 * total_us as f64).round() as u64;
                    let replaying = self.session.snap.measuring
                        && self.session.snap.mode == crate::app::Mode::Replay
                        && self.session.snap.replay.is_some();
                    if replaying && target > pos_us {
                        self.play_replay_to_us(target);
                    } else {
                        self.view_replay_time_us(target);
                    }
                }
            }
            ReplayBarAction::PrevTrigger | ReplayBarAction::NextTrigger => {
                let pos = self.session.snap.replay.map(|(pos, _)| pos).unwrap_or(0);
                let fires = &self.session.snap.trigger_fires;
                let target = if matches!(action, ReplayBarAction::PrevTrigger) {
                    fires
                        .iter()
                        .map(|fire| fire.at_us)
                        .filter(|at| *at < pos)
                        .max()
                } else {
                    fires.iter().map(|fire| fire.at_us).find(|at| *at > pos)
                };
                if let Some(target) = target {
                    self.view_replay_time_us(target);
                }
            }
        }
    }

    fn play_replay_to_us(&mut self, target_us: u64) {
        if self.ensure_replay_started() {
            self.session.send(BusCommand::ReplayPlayTo { target_us });
        }
    }

    fn view_replay_time_us(&mut self, t_us: u64) {
        let target_s = t_us as f64 / 1e6;
        for cfg in &self.session.graphics {
            let window_s = cfg.time_window_s.max(0.1);
            let view = self.ui.chart_views.entry(cfg.id).or_default();
            view.end_s = Some(target_s + window_s / 2.0);
        }
    }
}

fn draw_r_button(
    hits: &mut Vec<(Rect, Hit)>,
    view: &mut View<'_>,
    rect: Rect,
    label: &str,
    style: Style,
    action: ReplayAction,
    enabled: bool,
) {
    if rect.is_empty() {
        return;
    }
    let style = if enabled {
        style
    } else {
        Style::new()
            .fg(super::theme::palette().dim)
            .bg(super::theme::palette().button)
    };
    view.fill_char(rect, ' ', style);
    let text = TableState::clip_text(label, rect.w);
    let x = rect.x + rect.w.saturating_sub(text_width(&text)) / 2;
    view.print(x, rect.y, &text, style);
    if enabled {
        hits.push((rect, Hit::Replay(action)));
    }
}

pub(super) fn draw_replay_modal(app: &Session, ui: &mut Ui, view: &mut View<'_>, p: &Palette) {
    let width = view.width().saturating_sub(4).clamp(84, 132);
    let height = view.height().saturating_sub(2).clamp(24, 40);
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
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let accent = Style::new().fg(p.accent).bg(p.button);
    let bold = Style::new().fg(p.strong).bold();
    let error_style = Style::new().fg(p.error).bold();

    let hits = {
        let Some(Modal::ReplaySetup(state)) = ui.modal.as_mut() else {
            return;
        };
        state.sources_rect = None;
        state.recordings_rect = None;
        state.channels_rect = None;
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        view.print(
            rect.x + 1,
            rect.y,
            &format!(
                " Replay setup  ·  {} recording{} ",
                app.replay_scan.len(),
                if app.replay_scan.len() == 1 { "" } else { "s" }
            ),
            bold,
        );
        let close_x = rect.right().saturating_sub(8);
        draw_r_button(
            &mut hits,
            view,
            Rect::new(close_x, rect.y, 7, 1),
            "Close",
            btn,
            ReplayAction::Close,
            true,
        );
        let body = Rect::new(
            rect.x + 2,
            rect.y + 2,
            rect.w.saturating_sub(4),
            rect.h.saturating_sub(5),
        );
        let mut y = body.y;
        // Toolbar.
        let mut bx = body.x;
        draw_r_button(
            &mut hits,
            view,
            Rect::new(bx, y, 11, 1),
            "Add file…",
            primary,
            ReplayAction::AddFile,
            true,
        );
        bx += 12;
        draw_r_button(
            &mut hits,
            view,
            Rect::new(bx, y, 8, 1),
            "Refresh",
            btn,
            ReplayAction::Refresh,
            true,
        );
        bx += 9;
        let analyzing = app.snap.replay_analyzing;
        let analyze_label = if analyzing {
            match app.snap.replay_progress {
                Some(progress) => {
                    format!("Analyzing… {}%", (progress.clamp(0.0, 1.0) * 100.0).round())
                }
                None => "Analyzing…".to_string(),
            }
        } else {
            "Analyze".to_string()
        };
        let analyze_w = (text_width(&analyze_label) + 2) as u16;
        draw_r_button(
            &mut hits,
            view,
            Rect::new(bx, y, analyze_w, 1),
            &analyze_label,
            if analyzing { accent } else { btn },
            ReplayAction::Analyze,
            !app.log_path.is_empty() && !analyzing,
        );
        bx += analyze_w + 2;
        let count_text = format!("{} recording(s)", app.replay_scan.len());
        let cw = text_width(&count_text).min(body.right().saturating_sub(bx)) as u16;
        if cw > 0 {
            view.print(
                body.right().saturating_sub(cw),
                y,
                &TableState::clip_text(&count_text, cw),
                st(p.muted),
            );
        }
        y += 1;

        // Add-folder row.
        view.print(body.x, y, "Folder", st(p.muted));
        let add_folder_w = (text_width("Add folder") + 2) as u16;
        let folder_rect = Rect::new(
            body.x + 7,
            y,
            body.w.saturating_sub(7 + add_folder_w + 2),
            1,
        );
        if state.folder_active {
            let options = TextInputOptions::default()
                .styles(
                    Style::new().fg(p.text),
                    Style::new().fg(p.strong).bg(p.accent_bg),
                    Style::new().fg(p.dim),
                    Style::new().fg(p.background).bg(p.accent),
                )
                .placeholder("path to a recordings folder")
                .background(Style::new().fg(p.text).bg(p.input))
                .show_cursor(true);
            state
                .folder_input
                .render(view, folder_rect, ticks, &options);
        } else {
            let text = state.folder_input.text();
            let display = if text.is_empty() {
                "[path to a recordings folder]".to_string()
            } else {
                format!("[{text}]")
            };
            view.print(
                folder_rect.x,
                folder_rect.y,
                &TableState::clip_text(&display, folder_rect.w),
                Style::new()
                    .fg(if text.is_empty() { p.dim } else { p.text })
                    .bg(p.input),
            );
        }
        hits.push((folder_rect, Hit::Replay(ReplayAction::FocusFolder)));
        draw_r_button(
            &mut hits,
            view,
            Rect::new(
                body.right().saturating_sub(add_folder_w),
                y,
                add_folder_w,
                1,
            ),
            "Add folder",
            btn,
            ReplayAction::AddFolder,
            true,
        );
        y += 1;

        // Analyze progress bar when a background scan is running.
        if analyzing {
            let ratio = app.snap.replay_progress.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
            let label = format!("Scan {:>3}%", (ratio * 100.0).round() as u32);
            view.print(body.x, y, &label, st(p.muted));
            let bar_x = body.x + 10;
            if bar_x + 4 < body.right() {
                BarStyle::new(Fill::new(p.border_soft), Fill::new(p.accent))
                    .inset(0.28)
                    .draw_progress(
                        view,
                        Rect::new(bar_x, y, body.right().saturating_sub(bar_x), 1),
                        BarOrientation::Horizontal,
                        ratio,
                    );
            }
            y += 1;
        }

        // Saved sources.
        let folder_count = app.replay_folders.len();
        let file_count = app.replay_files.len();
        let source_count = folder_count + file_count;
        view.print(body.x, y, &format!("Sources ({source_count})"), st(p.muted));
        y += 1;
        let source_rows = source_count.clamp(1, 3) as u16;
        let sources_area = Rect::new(body.x, y, body.w, source_rows);
        state.sources_rect = Some(sources_area);
        state.sources_scroll.set_len(source_count);
        state.sources_scroll.set_viewport(source_rows);
        if source_count == 0 {
            view.print(
                body.x,
                y,
                "No saved sources. Add a file or a folder to keep it with the project.",
                st(p.dim),
            );
        } else {
            let entries: Vec<(String, String, bool)> = app
                .replay_folders
                .iter()
                .map(|folder| (folder.clone(), format!(" Folder  {folder}"), true))
                .chain(
                    app.replay_files
                        .iter()
                        .map(|file| (file.clone(), format!(" File    {file}"), false)),
                )
                .collect();
            let visible = state.sources_scroll.visible_range();
            for (slot, index) in visible.enumerate() {
                let Some((path, text, folder)) = entries.get(index) else {
                    break;
                };
                let ry = sources_area.y + slot as u16;
                view.print(
                    body.x,
                    ry,
                    &TableState::clip_text(text, body.w.saturating_sub(5)),
                    st(p.text),
                );
                draw_r_button(
                    &mut hits,
                    view,
                    Rect::new(body.right().saturating_sub(3), ry, 3, 1),
                    "×",
                    btn,
                    ReplayAction::RemoveSource(path.clone(), *folder),
                    true,
                );
            }
            if state.sources_scroll.can_scroll() {
                state.sources_scroll.draw_scrollbar(
                    view,
                    Rect::new(
                        body.right().saturating_sub(4),
                        sources_area.y,
                        1,
                        source_rows,
                    ),
                    Style::new().fg(p.border_soft).bg(p.panel),
                    Style::new().fg(p.dim),
                );
            }
        }
        y += source_rows + 1;

        // Reserve rows for generators, active summary and channel map.
        let avail = body.bottom().saturating_sub(y);
        let map_h = (avail * 2 / 5).clamp(5, 12).min(avail.saturating_sub(5));
        let below_h = 3u16;
        let rec_h = avail.saturating_sub(map_h + below_h).max(2);
        let rec = Rect::new(body.x, y, body.w, rec_h);
        state.recordings_rect = Some(rec);
        let marker_w = 6u16;
        let size_w = 9u16;
        let modified_w = 16u16;
        let folder_w = (body.w / 3).clamp(12, 28);
        let name_w = body
            .w
            .saturating_sub(marker_w + size_w + modified_w + folder_w + 4);
        let name_x = rec.x + marker_w + 1;
        let folder_x = name_x + name_w + 1;
        let modified_x = folder_x + folder_w + 1;
        let size_x = modified_x + modified_w + 1;
        view.print(
            rec.x,
            y,
            &TableState::clip_text(
                &format!(
                    "{:<marker_w$} {:<name_w$} {:<folder_w$} {:<modified_w$} {:>size_w$}",
                    "Active",
                    "Recording",
                    "Folder",
                    "Modified",
                    "Size",
                    marker_w = marker_w as usize,
                    name_w = name_w as usize,
                    folder_w = folder_w as usize,
                    modified_w = modified_w as usize,
                    size_w = size_w as usize,
                ),
                body.w,
            ),
            st(p.muted),
        );
        y += 1;
        let rows_area = Rect::new(rec.x, y, rec.w, rec.bottom().saturating_sub(y));
        state.recordings_scroll.set_len(app.replay_scan.len());
        state.recordings_scroll.set_viewport(rows_area.h);
        let visible = state.recordings_scroll.visible_range();
        if app.replay_scan.is_empty() {
            view.print(
                rows_area.x,
                rows_area.y,
                "No recordings found — add a folder or file, then Refresh.",
                st(p.dim),
            );
        } else {
            for (slot, index) in visible.enumerate() {
                let Some(file) = app.replay_scan.get(index) else {
                    break;
                };
                let ry = rows_area.y + slot as u16;
                let active = same_path(&app.log_path, &file.path);
                let row_rect = Rect::new(rows_area.x, ry, rows_area.w, 1);
                if active {
                    view.fill_bg(row_rect, p.selection_row);
                }
                let style = if active { bold } else { st(p.text) };
                view.print(
                    rows_area.x + 2,
                    ry,
                    if active { "●" } else { " " },
                    if active {
                        Style::new().fg(p.accent).bold()
                    } else {
                        st(p.dim)
                    },
                );
                view.print(
                    name_x,
                    ry,
                    &TableState::clip_text(&file.name, name_w),
                    style,
                );
                view.print(
                    folder_x,
                    ry,
                    &TableState::clip_text(&file.folder, folder_w),
                    st(p.muted),
                );
                view.print(
                    modified_x,
                    ry,
                    &TableState::clip_text(&format_modified(file.modified_ms), modified_w),
                    st(p.muted),
                );
                view.print_aligned(
                    size_x,
                    ry,
                    size_w,
                    &TableState::clip_text(&format_size(file.size), size_w),
                    canvat::Align::Right,
                    st(p.muted),
                );
                hits.push((row_rect, Hit::Replay(ReplayAction::Pick(file.path.clone()))));
            }
            if state.recordings_scroll.can_scroll() {
                state.recordings_scroll.draw_scrollbar(
                    view,
                    Rect::new(rows_area.right() - 1, rows_area.y, 1, rows_area.h),
                    Style::new().fg(p.border_soft).bg(p.panel),
                    Style::new().fg(p.dim),
                );
            }
        }
        y = rec.bottom();

        // Generators option.
        if y < body.bottom() {
            let gen_label = format!(
                "{} Run generators during replay",
                if app.replay_generators { "[x]" } else { "[ ]" }
            );
            let gen_w = (text_width(&gen_label) + 2) as u16;
            let can_toggle = !app.snap.measuring;
            let style = if !can_toggle {
                Style::new().fg(p.dim).bg(p.button)
            } else if app.replay_generators {
                primary
            } else {
                btn
            };
            if can_toggle {
                draw_r_button(
                    &mut hits,
                    view,
                    Rect::new(body.x, y, gen_w.min(body.w), 1),
                    &gen_label,
                    style,
                    ReplayAction::ToggleGenerators(!app.replay_generators),
                    true,
                );
            } else {
                view.print(body.x, y, &TableState::clip_text(&gen_label, body.w), style);
            }
            y += 1;
        }
        // Active recording summary.
        if y < body.bottom() {
            let log_name = Path::new(&app.log_path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let analysis = app
                .snap
                .replay_analysis
                .as_ref()
                .filter(|analysis| same_path(&analysis.path, &app.log_path));
            let text = if let Some(analysis) = analysis {
                format!("Active: {log_name} · {}", analysis_line(analysis))
            } else if log_name.is_empty() {
                "No active recording — pick one in the list above.".to_string()
            } else {
                format!("Active: {log_name} · Start plays it")
            };
            view.print(
                body.x,
                y,
                &TableState::clip_text(&text, body.w),
                if app.snap.measuring {
                    st(p.accent)
                } else {
                    st(p.muted)
                },
            );
            y += 1;
        }
        if y < body.bottom() {
            y += 1;
        }

        // Channel map.
        let rows = replay_rows(app);
        let routed = rows.iter().filter(|row| row.target.is_some()).count();
        let dropped_frames: u64 = rows
            .iter()
            .filter(|row| row.target.is_none())
            .map(|row| row.count)
            .sum();
        let absent = rows.iter().filter(|row| row.count == 0).count();
        let map_rect = Rect::new(body.x, y, body.w, body.bottom().saturating_sub(y));
        state.channels_rect = Some(map_rect);
        let mut header = if rows.is_empty() {
            "Channel map · no channels yet".to_string()
        } else {
            format!(
                "Channel map · {routed} of {} channel{} routed",
                rows.len(),
                if rows.len() == 1 { "" } else { "s" }
            )
        };
        if dropped_frames > 0 {
            header.push_str(&format!(" · {dropped_frames} frame(s) not replayed"));
        }
        if absent > 0 {
            header.push_str(&format!(" · {absent} saved row(s) not in recording"));
        }
        if map_rect.h >= 1 {
            view.print(
                map_rect.x,
                map_rect.y,
                &TableState::clip_text(&header, map_rect.w),
                st(p.muted),
            );
        }
        if map_rect.h >= 2 {
            let list = Rect::new(
                map_rect.x,
                map_rect.y + 1,
                map_rect.w,
                map_rect.h.saturating_sub(1),
            );
            state.channels_scroll.set_len(rows.len());
            state.channels_scroll.set_viewport(list.h);
            let visible = state.channels_scroll.visible_range();
            for (slot, index) in visible.enumerate() {
                let Some(row) = rows.get(index) else {
                    break;
                };
                let ry = list.y + slot as u16;
                let channel = match row.kind {
                    LogBusKind::Can => format!("Channel {}", row.raw + 1),
                    LogBusKind::Fr | LogBusKind::Eth => format!("#{}", row.raw),
                };
                let count = if row.count == 0 {
                    "saved · not in recording".to_string()
                } else {
                    format!("{} frames", row.count)
                };
                let text = format!(" {} · {} · {}", kind_title(row.kind), channel, count);
                let target_w = 25u16.min(list.w / 3).max(12);
                view.print(
                    list.x,
                    ry,
                    &TableState::clip_text(&text, list.w.saturating_sub(target_w + 4)),
                    if row.target.is_some() {
                        st(p.text)
                    } else {
                        Style::new().fg(p.warning)
                    },
                );
                let landing = match row.target {
                    Some(bus) => bus_display(app, row.kind, bus),
                    None => "not replayed".to_string(),
                };
                let label = match row.target_kind {
                    ReplayTarget::Same => format!("As-is → {landing} ▾"),
                    ReplayTarget::Drop => "No replay ▾".to_string(),
                    ReplayTarget::Cluster(_) => format!("{landing} · saved ▾"),
                };
                draw_r_button(
                    &mut hits,
                    view,
                    Rect::new(
                        list.x + list.w.saturating_sub(target_w + 4),
                        ry,
                        target_w,
                        1,
                    ),
                    &label,
                    if row.configured { accent } else { btn },
                    ReplayAction::MapCycle(row.kind, row.raw),
                    true,
                );
            }
            if rows.is_empty() {
                view.print(
                    list.x,
                    list.y,
                    "Pick a recording above; the channel numbers it carries are listed here.",
                    st(p.dim),
                );
            }
            if state.channels_scroll.can_scroll() {
                state.channels_scroll.draw_scrollbar(
                    view,
                    Rect::new(list.right() - 1, list.y, 1, list.h),
                    Style::new().fg(p.border_soft).bg(p.panel),
                    Style::new().fg(p.dim),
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
                    "Folders are saved with the project; the Active row swaps the replay source without starting playback.",
                    rect.w.saturating_sub(4),
                ),
                st(p.dim),
            );
        }
        hits
    };
    ui.hits.extend(hits);
}
