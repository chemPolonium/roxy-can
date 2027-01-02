//! Replay setup window: sources, recordings, analyze, channel map and the
//! replay playback controls (Play for / Go / progress track).

use std::path::Path;

use canvat::{
    BarOrientation, BarStyle, Fill, Key, KeyEvent, Line, MouseButton, MouseEvent, MouseKind, Rect,
    ScrollState, Style, TableState, TextInputState, View, text_width,
};

use super::app::{Hit, MenuAction, Modal, NativeApp, Ui};
use super::form;
use super::theme::{self, Palette, st, title_style};
use crate::app::App as Session;
use crate::bus::{BusCommand, ReplayAnalysisView};
use crate::replay_map::{LogBusKind, ReplayMap, ReplayTarget};

#[derive(Clone, Debug)]
pub(super) enum ReplayAction {
    Close,
    AddFile,
    AddFolder,
    Refresh,
    Analyze,
    RemoveSource(String, bool),
    Pick(String),
    QueueAddFile,
    QueueAddAll,
    QueueClear,
    QueueMoveUp(usize),
    QueueMoveDown(usize),
    QueueRemove(usize),
    ToggleGenerators(bool),
    MapMenu(LogBusKind, u8),
    SetMap(LogBusKind, u8, ReplayMapChoice),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ReplayMapChoice {
    Same,
    Bus(u8),
    Drop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReplayBarAction {
    PlayFor,
    OpenPlayTo,
    TrackSeek,
}

pub(super) const PLAY_FOR_CHOICES: [u64; 9] = [
    10_000, 50_000, 100_000, 500_000, 1_000_000, 5_000_000, 10_000_000, 30_000_000, 60_000_000,
];

pub(super) fn fmt_play_for(us: u64) -> String {
    match us {
        100_000 => ".1s".to_string(),
        500_000 => ".5s".to_string(),
        _ if us >= 1_000_000 && us.is_multiple_of(1_000_000) => {
            format!("{} s", us / 1_000_000)
        }
        _ if us >= 1_000_000 => format!("{:.1} s", us as f64 / 1e6),
        _ => format!("{:.0} ms", us as f64 / 1e3),
    }
}

pub(super) struct ReplayModal {
    pub error: String,
    pub sources_scroll: ScrollState,
    pub recordings_scroll: ScrollState,
    pub queue_scroll: ScrollState,
    pub channels_scroll: ScrollState,
    pub sources_rect: Option<Rect>,
    pub recordings_rect: Option<Rect>,
    pub queue_rect: Option<Rect>,
    pub channels_rect: Option<Rect>,
    pub sources_lane: Option<Rect>,
    pub recordings_lane: Option<Rect>,
    pub queue_lane: Option<Rect>,
    pub channels_lane: Option<Rect>,
}

impl ReplayModal {
    pub(super) fn new() -> Self {
        Self {
            error: String::new(),
            sources_scroll: ScrollState::new(),
            recordings_scroll: ScrollState::new(),
            queue_scroll: ScrollState::new(),
            channels_scroll: ScrollState::new(),
            sources_rect: None,
            recordings_rect: None,
            queue_rect: None,
            channels_rect: None,
            sources_lane: None,
            recordings_lane: None,
            queue_lane: None,
            channels_lane: None,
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
        .unwrap_or_else(|| "时长未知".into());
    format!(
        "{duration} · {} 帧 · {} CAN / {} FR / {} ETH 通道",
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

    fn finish_replay_queue_action(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            Err(error) => self.replay_error(error),
        }
    }

    pub(super) fn apply_replay_folder(&mut self, path: String) {
        match self.session.add_replay_folder(path) {
            Ok(count) => {
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
                self.session.status = format!("已添加回放文件夹 · {count} 个录制文件");
            }
            Err(error) => self.replay_error(error),
        }
    }

    pub(super) fn open_replay_setup_modal(&mut self) {
        self.ui.modal = Some(Modal::ReplaySetup(Box::new(ReplayModal::new())));
        self.ui.close_menu();
        self.ui.picker = None;
        self.ui.active_input = None;
    }

    pub(super) fn open_replay_play_to_modal(&mut self) {
        self.ui.modal = Some(Modal::ReplayPlayTo {
            input: TextInputState::new(),
            error: String::new(),
        });
        self.ui.close_menu();
        self.ui.picker = None;
        self.ui.active_input = None;
    }

    pub(super) fn apply_replay_play_to(&mut self) -> bool {
        let parsed = match &self.ui.modal {
            Some(Modal::ReplayPlayTo { input, .. }) => input
                .text()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite()),
            _ => None,
        };
        let Some(seconds) = parsed else {
            if let Some(Modal::ReplayPlayTo { error, .. }) = self.ui.modal.as_mut() {
                *error = "请输入有限的秒数".to_string();
            }
            return false;
        };
        if seconds < 0.0 {
            if let Some(Modal::ReplayPlayTo { error, .. }) = self.ui.modal.as_mut() {
                *error = "时间不能为负数".to_string();
            }
            return false;
        }
        self.ui.modal = None;
        self.play_replay_to_us((seconds * 1e6).round() as u64);
        true
    }

    pub(super) fn handle_replay_key(&mut self, ev: KeyEvent) {
        if ev.key == Key::Esc {
            self.execute_replay_action(ReplayAction::Close);
        }
    }

    pub(super) fn handle_replay_mouse(&mut self, m: MouseEvent) {
        if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
            let dragging = [
                (state.sources_lane, state.sources_scroll.is_dragging()),
                (state.recordings_lane, state.recordings_scroll.is_dragging()),
                (state.queue_lane, state.queue_scroll.is_dragging()),
                (state.channels_lane, state.channels_scroll.is_dragging()),
            ];
            if dragging.iter().any(|(_, active)| *active) {
                if let Some(lane) = dragging[0].0
                    && dragging[0].1
                {
                    state.sources_scroll.handle_scrollbar_mouse(lane, m);
                } else if let Some(lane) = dragging[1].0
                    && dragging[1].1
                {
                    state.recordings_scroll.handle_scrollbar_mouse(lane, m);
                } else if let Some(lane) = dragging[2].0
                    && dragging[2].1
                {
                    state.queue_scroll.handle_scrollbar_mouse(lane, m);
                } else if let Some(lane) = dragging[3].0
                    && dragging[3].1
                {
                    state.channels_scroll.handle_scrollbar_mouse(lane, m);
                }
                return;
            }
            if matches!(m.kind, MouseKind::Move) {
                if let Some(lane) = state.sources_lane {
                    state.sources_scroll.handle_scrollbar_mouse(lane, m);
                } else {
                    state.sources_scroll.clear_scrollbar_hover();
                }
                if let Some(lane) = state.recordings_lane {
                    state.recordings_scroll.handle_scrollbar_mouse(lane, m);
                } else {
                    state.recordings_scroll.clear_scrollbar_hover();
                }
                if let Some(lane) = state.queue_lane {
                    state.queue_scroll.handle_scrollbar_mouse(lane, m);
                } else {
                    state.queue_scroll.clear_scrollbar_hover();
                }
                if let Some(lane) = state.channels_lane {
                    state.channels_scroll.handle_scrollbar_mouse(lane, m);
                } else {
                    state.channels_scroll.clear_scrollbar_hover();
                }
                return;
            }
            if matches!(m.kind, MouseKind::Down(MouseButton::Left)) {
                if let Some(lane) = state.sources_lane
                    && lane.contains(m.x, m.y)
                {
                    state.sources_scroll.handle_scrollbar_mouse(lane, m);
                    return;
                }
                if let Some(lane) = state.recordings_lane
                    && lane.contains(m.x, m.y)
                {
                    state.recordings_scroll.handle_scrollbar_mouse(lane, m);
                    return;
                }
                if let Some(lane) = state.queue_lane
                    && lane.contains(m.x, m.y)
                {
                    state.queue_scroll.handle_scrollbar_mouse(lane, m);
                    return;
                }
                if let Some(lane) = state.channels_lane
                    && lane.contains(m.x, m.y)
                {
                    state.channels_scroll.handle_scrollbar_mouse(lane, m);
                    return;
                }
            }
        }
        if matches!(m.kind, MouseKind::ScrollUp | MouseKind::ScrollDown) {
            if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                if let Some(rect) = state.sources_rect
                    && rect.contains(m.x, m.y)
                {
                    state.sources_scroll.handle_mouse(rect, m);
                } else if let Some(rect) = state.recordings_rect
                    && rect.contains(m.x, m.y)
                {
                    state.recordings_scroll.handle_mouse(rect, m);
                } else if let Some(rect) = state.queue_rect
                    && rect.contains(m.x, m.y)
                {
                    state.queue_scroll.handle_mouse(rect, m);
                } else if let Some(rect) = state.channels_rect
                    && rect.contains(m.x, m.y)
                {
                    state.channels_scroll.handle_mouse(rect, m);
                }
            }
            return;
        }
        if let MouseKind::Down(button) = m.kind {
            let hit = self.take_modal_hit(m);
            if button == MouseButton::Left
                && let Some(Hit::Replay(action)) = hit
            {
                match action {
                    ReplayAction::Pick(path) if m.clicks >= 2 => {
                        self.execute_replay_action(ReplayAction::Pick(path.clone()));
                        let loaded = same_path(&self.session.log_path, &path)
                            && !self.session.status.contains("failed");
                        if loaded
                            && !self
                                .session
                                .replay_queue
                                .iter()
                                .any(|queued| same_path(queued, &path))
                        {
                            let result = self.session.add_to_replay_queue(path.clone());
                            match result {
                                Ok(()) => {
                                    self.finish_replay_queue_action(Ok(()));
                                    let name = Path::new(&path)
                                        .file_name()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or(path);
                                    self.session.status = format!("已加入播放队列 · {name}");
                                }
                                Err(error) => self.replay_error(error),
                            }
                        }
                    }
                    action => self.execute_replay_action(action),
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
                        "录制文件 (*.asc *.blf *.pcap *.pcapng)",
                        "*.asc;*.blf;*.pcap;*.pcapng",
                    ),
                    ("ASC (*.asc)", "*.asc"),
                    ("BLF (*.blf)", "*.blf"),
                    ("PCAP (*.pcap *.pcapng)", "*.pcap;*.pcapng"),
                ];
                let paths = NativeApp::pick_open_paths_owner(
                    self.ui.window_handle,
                    "添加回放录制文件",
                    filters.to_vec(),
                );
                if paths.is_empty() {
                    return;
                }
                let selected = paths.len();
                let paths: Vec<String> = paths
                    .into_iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
                match self.session.add_replay_files(paths) {
                    Ok(count) => {
                        if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                            state.error.clear();
                        }
                        self.session.status = if selected == 1 {
                            format!("已添加回放源 · {count} 个录制文件")
                        } else {
                            format!("已添加回放源 · {selected} 个文件 · {count} 个录制文件")
                        };
                    }
                    Err(error) => self.replay_error(error),
                }
            }
            ReplayAction::AddFolder => {
                let initial = Path::new(&self.session.log_path).parent();
                let Some(path) = NativeApp::pick_folder_path_owner(
                    self.ui.window_handle,
                    "添加回放文件夹",
                    initial,
                ) else {
                    return;
                };
                self.apply_replay_folder(path.to_string_lossy().into_owned());
            }
            ReplayAction::Refresh => {
                self.session.refresh_replay_sources();
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
                self.session.status = format!("{} 个回放录制文件", self.session.replay_scan.len());
            }
            ReplayAction::Analyze => {
                if self.session.log_path.trim().is_empty() {
                    self.replay_error("请先选择录制文件");
                    return;
                }
                if self.session.snap.replay_analyzing {
                    self.replay_error("所选录制文件正在分析");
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
            ReplayAction::QueueAddFile => {
                let path = self.session.log_path.clone();
                let result = self.session.add_to_replay_queue(path);
                self.finish_replay_queue_action(result.map(|_| ()));
            }
            ReplayAction::QueueAddAll => {
                let result = self.session.add_scan_to_replay_queue();
                match result {
                    Ok(count) => {
                        if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                            state.error.clear();
                        }
                        self.session.status = format!("已将 {count} 个录制文件加入播放队列");
                    }
                    Err(error) => self.replay_error(error),
                }
            }
            ReplayAction::QueueClear => {
                let result = self.session.clear_replay_queue();
                self.finish_replay_queue_action(result);
            }
            ReplayAction::QueueMoveUp(index) => {
                let result = self.session.move_replay_queue(index, -1);
                self.finish_replay_queue_action(result);
            }
            ReplayAction::QueueMoveDown(index) => {
                let result = self.session.move_replay_queue(index, 1);
                self.finish_replay_queue_action(result);
            }
            ReplayAction::QueueRemove(index) => {
                let result = self.session.remove_from_replay_queue(index);
                self.finish_replay_queue_action(result);
            }
            ReplayAction::ToggleGenerators(on) => {
                if self.session.snap.measuring {
                    self.replay_error("更改发生器注入前请先停止测量");
                    return;
                }
                self.session.replay_generators = on;
                self.session.send(BusCommand::SetReplayGenerators { on });
                if let Some(Modal::ReplaySetup(state)) = self.ui.modal.as_mut() {
                    state.error.clear();
                }
            }
            ReplayAction::MapMenu(kind, raw) => {
                let rows = replay_rows(&self.session);
                if !rows.iter().any(|row| row.kind == kind && row.raw == raw) {
                    return;
                }
                let choices = bus_choices(&self.session, kind);
                let map = &self.session.snap.replay_map;
                let current = map.target(kind, raw);
                let mut options = vec![(
                    "原样".to_string(),
                    current == ReplayTarget::Same,
                    MenuAction::ReplayCmd(ReplayAction::SetMap(kind, raw, ReplayMapChoice::Same)),
                )];
                for (bus, name) in choices {
                    let active = match current {
                        ReplayTarget::Cluster(cluster) => {
                            cluster_of(&self.session, kind, bus) == Some(cluster.0)
                        }
                        _ => false,
                    };
                    options.push((
                        name,
                        active,
                        MenuAction::ReplayCmd(ReplayAction::SetMap(
                            kind,
                            raw,
                            ReplayMapChoice::Bus(bus),
                        )),
                    ));
                }
                options.push((
                    "不回放".to_string(),
                    current == ReplayTarget::Drop,
                    MenuAction::ReplayCmd(ReplayAction::SetMap(kind, raw, ReplayMapChoice::Drop)),
                ));
                self.open_dropdown(options);
            }
            ReplayAction::SetMap(kind, raw, choice) => {
                let rows = replay_rows(&self.session);
                if !rows.iter().any(|row| row.kind == kind && row.raw == raw) {
                    return;
                }
                let mut map = self.session.snap.replay_map.clone();
                match choice {
                    ReplayMapChoice::Same => map.forget(kind, raw),
                    ReplayMapChoice::Drop => map.set(kind, raw, None),
                    ReplayMapChoice::Bus(bus) => {
                        let Some(cluster) = cluster_of(&self.session, kind, bus) else {
                            self.replay_error(format!(
                                "{} 没有可用于通道映射的集群",
                                bus_display(&self.session, kind, bus)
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
        if self.session.replay_queue.is_empty() {
            self.session
                .fail("播放队列为空；请在 设置 → 回放设置 中添加录制文件");
            return false;
        }
        if self.session.snap.run_mode != crate::app::Mode::Replay {
            self.session
                .send(BusCommand::SetRunMode(crate::app::Mode::Replay));
            self.session.status = "回放模式".to_string();
        }
        self.session.replay();
        self.ui.rate_window.clear();
        true
    }

    pub(super) fn handle_replay_bar_action(&mut self, action: ReplayBarAction, fx: f32) {
        match action {
            ReplayBarAction::PlayFor => {
                let duration = self.ui.replay_play_for_us;
                if self.ensure_replay_started() {
                    self.session.send(BusCommand::ReplayPlayFor {
                        duration_us: duration,
                    });
                }
            }
            ReplayBarAction::OpenPlayTo => self.open_replay_play_to_modal(),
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
            let window_s = super::chart::nearest_chart_window(cfg.time_window_s).clamp(
                super::chart::MIN_CHART_WINDOW_S,
                super::chart::MAX_CHART_WINDOW_S,
            );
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
    super::theme::render_button(view, rect, label, style, enabled);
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
    let btn = Style::new().fg(p.text).bg(p.button);
    let primary = Style::new().fg(p.background).bg(p.accent).bold();
    let accent = Style::new().fg(p.accent).bg(p.button);
    let bold = Style::new().fg(p.strong).bold();

    let hits = {
        let Some(Modal::ReplaySetup(state)) = ui.modal.as_mut() else {
            return;
        };
        state.sources_rect = None;
        state.recordings_rect = None;
        state.queue_rect = None;
        state.channels_rect = None;
        state.sources_lane = None;
        state.recordings_lane = None;
        state.queue_lane = None;
        state.channels_lane = None;
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        view.print(
            rect.x + 1,
            rect.y,
            &format!(" 回放设置  ·  {} 个录制文件 ", app.replay_scan.len()),
            title_style(p),
        );
        let close_x = rect.right().saturating_sub(8);
        draw_r_button(
            &mut hits,
            view,
            Rect::new(close_x, rect.y, 7, 1),
            "Esc",
            btn,
            ReplayAction::Close,
            true,
        );
        let body = Rect::new(
            rect.x + 2,
            rect.y + 2,
            rect.w.saturating_sub(4),
            rect.h.saturating_sub(4),
        );
        let mut y = body.y;
        // Toolbar.
        let mut bx = body.x;
        draw_r_button(
            &mut hits,
            view,
            Rect::new(bx, y, 11, 1),
            "添加文件…",
            primary,
            ReplayAction::AddFile,
            true,
        );
        bx += 12;
        let add_folder_w = (text_width("添加文件夹…") + 2) as u16;
        draw_r_button(
            &mut hits,
            view,
            Rect::new(bx, y, add_folder_w, 1),
            "添加文件夹…",
            btn,
            ReplayAction::AddFolder,
            true,
        );
        bx += add_folder_w + 1;
        draw_r_button(
            &mut hits,
            view,
            Rect::new(bx, y, 8, 1),
            "刷新",
            btn,
            ReplayAction::Refresh,
            true,
        );
        bx += 9;
        let analyzing = app.snap.replay_analyzing;
        let analyze_label = if analyzing {
            match app.snap.replay_progress {
                Some(progress) => {
                    format!("分析中… {}%", (progress.clamp(0.0, 1.0) * 100.0).round())
                }
                None => "分析中…".to_string(),
            }
        } else {
            "分析".to_string()
        };
        let analyze_w = (text_width(&analyze_label)
            .max(text_width("分析"))
            .max(text_width("分析中… 100%"))
            + 2) as u16;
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
        let count_text = format!("{} 个录制文件", app.replay_scan.len());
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

        // Analyze progress bar when a background scan is running.
        if analyzing {
            let ratio = app.snap.replay_progress.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
            let label = format!("扫描 {:>3}%", (ratio * 100.0).round() as u32);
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
        view.print(body.x, y, &format!("源（{source_count}）"), st(p.muted));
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
                "没有已保存的源。添加文件或文件夹可将其保留在工程中。",
                st(p.dim),
            );
        } else {
            let entries: Vec<(String, String, bool)> = app
                .replay_folders
                .iter()
                .enumerate()
                .map(|(index, folder)| {
                    (
                        folder.clone(),
                        format!("{:>2}  文件夹  {folder}", index + 1),
                        true,
                    )
                })
                .chain(app.replay_files.iter().enumerate().map(|(index, file)| {
                    (
                        file.clone(),
                        format!("{:>2}  文件    {file}", folder_count + index + 1),
                        false,
                    )
                }))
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
                let lane = Rect::new(
                    body.right().saturating_sub(4),
                    sources_area.y,
                    1,
                    source_rows,
                );
                state
                    .sources_scroll
                    .draw_scrollbar(view, lane, &p.scrollbar_style());
                state.sources_lane = Some(lane);
            }
        }
        y += source_rows + 1;

        // Recording files discovered from the numbered sources above.
        let files_title = format!("录制文件（{}）", app.replay_scan.len());
        view.print(body.x, y, &files_title, st(p.muted));
        let hint = "双击加入队列";
        let hint_w = text_width(hint) as u16;
        let title_w = text_width(&files_title) as u16;
        if body.w >= title_w + hint_w + 2 {
            view.print(body.right().saturating_sub(hint_w), y, hint, st(p.dim));
        }
        y += 1;

        // Reserve rows for recordings, the ordered playback queue,
        // generators/summary and the channel map.
        let avail = body.bottom().saturating_sub(y);
        let queue_rows = if avail >= 24 { 3u16 } else { 2u16 };
        let queue_h = 1 + queue_rows;
        let below_h = 3u16;
        let base = avail.saturating_sub(queue_h + below_h).max(4);
        let map_h = (base * 2 / 5).clamp(4, 10).min(base.saturating_sub(2));
        let rec_h = base.saturating_sub(map_h).max(2);
        let rec = Rect::new(body.x, y, body.w, rec_h);
        state.recordings_rect = Some(rec);
        let marker_w = 2u16;
        let source_w = 6u16;
        let size_w = 9u16;
        let modified_w = 16u16;
        let name_w = body
            .w
            .saturating_sub(marker_w + source_w + size_w + modified_w + 4);
        let name_x = rec.x + marker_w + 1;
        let source_x = name_x + name_w + 1;
        let modified_x = source_x + source_w + 1;
        let size_x = modified_x + modified_w + 1;
        view.print(
            rec.x,
            y,
            &TableState::clip_text(
                &format!(
                    "{:>marker_w$} {:<name_w$} {:>source_w$} {:<modified_w$} {:>size_w$}",
                    "",
                    "文件",
                    "来源",
                    "修改时间",
                    "大小",
                    marker_w = marker_w as usize,
                    name_w = name_w as usize,
                    source_w = source_w as usize,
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
                "没有录制文件 — 请添加文件或文件夹源，然后刷新。",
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
                    rows_area.x + 1,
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
                    source_x,
                    ry,
                    &TableState::clip_text(
                        &format!("{:>source_w$}", file.source, source_w = source_w as usize),
                        source_w,
                    ),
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
                let lane = Rect::new(rows_area.right() - 1, rows_area.y, 1, rows_area.h);
                state
                    .recordings_scroll
                    .draw_scrollbar(view, lane, &p.scrollbar_style());
                state.recordings_lane = Some(lane);
            }
        }
        y = rec.bottom();

        // Ordered playback queue.
        let queue_locked = app.replay_queue_locked();
        let queue_header = format!(
            "播放队列（{}）{}",
            app.replay_queue.len(),
            if queue_locked {
                " · 停止后可编辑"
            } else if app.replay_queue.is_empty() {
                " · 添加录制文件后可开始"
            } else {
                " · 开始 按 1..N 播放"
            }
        );
        let mut qrx = body.right().saturating_sub(1);
        for (label, action) in [
            ("清空", ReplayAction::QueueClear),
            ("全部入队", ReplayAction::QueueAddAll),
            ("文件入队", ReplayAction::QueueAddFile),
        ] {
            let w = (text_width(label) + 2) as u16;
            if qrx < w {
                break;
            }
            qrx = qrx.saturating_sub(w);
            draw_r_button(
                &mut hits,
                view,
                Rect::new(qrx, y, w, 1),
                label,
                btn,
                action,
                !queue_locked,
            );
            qrx = qrx.saturating_sub(1);
        }
        let q_header_w = qrx.saturating_sub(body.x + 1);
        if q_header_w > 0 {
            view.print(
                body.x,
                y,
                &TableState::clip_text(&queue_header, q_header_w),
                st(p.muted),
            );
        }
        y += 1;
        let queue_area = Rect::new(body.x, y, body.w, queue_rows);
        state.queue_rect = Some(queue_area);
        state.queue_scroll.set_len(app.replay_queue.len());
        state.queue_scroll.set_viewport(queue_rows);
        if app.replay_queue.is_empty() {
            view.print(
                queue_area.x,
                queue_area.y,
                &TableState::clip_text(
                    " 队列中没有录制文件 — 双击文件，或选中后按 文件入队，或按 全部入队。",
                    queue_area.w.saturating_sub(1),
                ),
                st(p.dim),
            );
        } else {
            let visible = state.queue_scroll.visible_range();
            for (slot, index) in visible.enumerate() {
                let Some(path) = app.replay_queue.get(index) else {
                    break;
                };
                let ry = queue_area.y + slot as u16;
                let row_rect = Rect::new(queue_area.x, ry, queue_area.w.saturating_sub(1), 1);
                let active = same_path(&app.log_path, path);
                let playing = app.replay_queue_running && app.replay_queue_pos == index;
                if active || playing {
                    view.fill_bg(row_rect, p.selection_row);
                }
                let style = if playing {
                    Style::new().fg(p.accent).bold()
                } else if active {
                    bold
                } else {
                    st(p.text)
                };
                view.print(
                    queue_area.x + 1,
                    ry,
                    if playing {
                        "▶"
                    } else if active {
                        "●"
                    } else {
                        " "
                    },
                    if playing || active {
                        Style::new().fg(p.accent).bold()
                    } else {
                        st(p.dim)
                    },
                );
                let num_text = format!("{:>2}.", index + 1);
                view.print(queue_area.x + 3, ry, &num_text, st(p.muted));
                let controls_x = body.right().saturating_sub(13);
                let name_x = queue_area.x + 7;
                let name_w = controls_x.saturating_sub(name_x + 1);
                let name = Path::new(path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone());
                view.print(name_x, ry, &TableState::clip_text(&name, name_w), style);
                let editable = !queue_locked;
                draw_r_button(
                    &mut hits,
                    view,
                    Rect::new(controls_x, ry, 3, 1),
                    "↑",
                    btn,
                    ReplayAction::QueueMoveUp(index),
                    editable && index > 0,
                );
                draw_r_button(
                    &mut hits,
                    view,
                    Rect::new(controls_x + 4, ry, 3, 1),
                    "↓",
                    btn,
                    ReplayAction::QueueMoveDown(index),
                    editable && index + 1 < app.replay_queue.len(),
                );
                draw_r_button(
                    &mut hits,
                    view,
                    Rect::new(controls_x + 8, ry, 3, 1),
                    "×",
                    btn,
                    ReplayAction::QueueRemove(index),
                    editable,
                );
                if !queue_locked {
                    hits.push((row_rect, Hit::Replay(ReplayAction::Pick(path.clone()))));
                }
            }
            if state.queue_scroll.can_scroll() {
                let lane = Rect::new(queue_area.right() - 1, queue_area.y, 1, queue_area.h);
                state
                    .queue_scroll
                    .draw_scrollbar(view, lane, &p.scrollbar_style());
                state.queue_lane = Some(lane);
            }
        }
        y += queue_rows;

        // Generators option.
        if y < body.bottom() {
            let gen_label = "回放时运行发生器";
            let gen_w = theme::checkbox_width(gen_label).min(body.w);
            let can_toggle = !app.snap.measuring;
            let rect = Rect::new(body.x, y, gen_w, 1);
            theme::render_checkbox(
                view,
                rect,
                gen_label,
                app.replay_generators,
                Style::new()
                    .fg(if app.replay_generators {
                        p.accent
                    } else {
                        p.text
                    })
                    .bg(p.panel),
                can_toggle,
            );
            if can_toggle {
                hits.push((
                    rect,
                    Hit::Replay(ReplayAction::ToggleGenerators(!app.replay_generators)),
                ));
            }
            y += 1;
        }
        // Preview/analyze target, not playback source.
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
            let queue_note = if app.replay_queue_running && !app.replay_queue.is_empty() {
                format!(
                    " · 队列 {}/{}",
                    (app.replay_queue_pos + 1).min(app.replay_queue.len()),
                    app.replay_queue.len()
                )
            } else if !app.replay_queue.is_empty() {
                format!(" · 队列 {} 项", app.replay_queue.len())
            } else {
                " · 播放队列为空".to_string()
            };
            let text = if let Some(analysis) = analysis {
                format!("预览: {log_name} · {}{queue_note}", analysis_line(analysis))
            } else if log_name.is_empty() {
                "没有预览文件 — 点击录制文件以查看。".to_string()
            } else {
                format!("预览: {log_name}{queue_note}")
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
            "通道映射 · 尚无通道".to_string()
        } else {
            format!("通道映射 · 已映射 {routed}/{} 个通道", rows.len())
        };
        if dropped_frames > 0 {
            header.push_str(&format!(" · {dropped_frames} 帧未回放"));
        }
        if absent > 0 {
            header.push_str(&format!(" · {absent} 条已保存行不在录制中"));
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
                    LogBusKind::Can => format!("通道 {}", row.raw + 1),
                    LogBusKind::Fr | LogBusKind::Eth => format!("#{}", row.raw),
                };
                let count = if row.count == 0 {
                    "已保存 · 不在录制中".to_string()
                } else {
                    format!("{} 帧", row.count)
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
                    None => "不回放".to_string(),
                };
                let label = match row.target_kind {
                    ReplayTarget::Same => format!("原样 → {landing} ▾"),
                    ReplayTarget::Drop => "不回放 ▾".to_string(),
                    ReplayTarget::Cluster(_) => format!("{landing} · 已保存 ▾"),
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
                    ReplayAction::MapMenu(row.kind, row.raw),
                    true,
                );
            }
            if rows.is_empty() {
                view.print(
                    list.x,
                    list.y,
                    "在上方选择录制文件；其中包含的通道号会列在这里。",
                    st(p.dim),
                );
            }
            if state.channels_scroll.can_scroll() {
                let lane = Rect::new(list.right() - 1, list.y, 1, list.h);
                state
                    .channels_scroll
                    .draw_scrollbar(view, lane, &p.scrollbar_style());
                state.channels_lane = Some(lane);
            }
        }
        let footer_y = rect.bottom().saturating_sub(1);
        form::footer_rule(view, rect, footer_y.saturating_sub(1), p);
        if !state.error.is_empty() {
            form::footer_text(
                view,
                rect,
                footer_y,
                &format!("错误: {}", state.error),
                form::footer_error_style(p),
                p,
            );
        } else {
            form::footer_text(
                view,
                rect,
                footer_y,
                "单击文件可预览/分析；双击加入播放队列。开始 会播放队列。",
                form::footer_hint_style(p),
                p,
            );
        }
        hits
    };
    ui.hits.extend(hits);
}
