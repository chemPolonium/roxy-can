//! Replay blocks and log replay control.

use super::*;

impl BusCore {
    /// Adds a replay block. New blocks start disabled: nothing transmits
    /// until the user says so, whichever way the toggle flips later.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn add_replay_block(
        &mut self,
        name: String,
        channel: u8,
        path: String,
        node_filter: Option<String>,
        attached: Option<(u8, String)>,
        ids: Vec<(u32, bool)>,
        status: &mut String,
    ) {
        self.block_counter += 1;
        let mut block = crate::block::ReplayBlock::new(
            self.block_counter,
            name,
            channel,
            path,
            node_filter,
            attached,
            ids,
            false,
        );
        if block.enabled {
            let dbc = self
                .model_dbs
                .get(block.channel as usize)
                .and_then(|db| db.clone());
            let node_ids = block
                .node_filter
                .as_deref()
                .and_then(|node| self.model_node_tx_ids(block.channel, node));
            block.load_queue_with(dbc.as_deref(), node_ids, self.sim_t_us);
        }
        *status = format!("replay block `{}` added (disabled)", block.name);
        self.replay_blocks.push(block);
        self.nodes_dirty = true;
    }

    /// Rewrites one block's declaration. An enabled block reloads its
    /// queue against the current database, so the edit lands immediately;
    /// a disabled one just carries the new text until it is enabled.
    // The signature mirrors the `SetReplayBlock` command one-to-one; a
    // payload struct would just relocate the field list.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn set_replay_block(
        &mut self,
        id: u64,
        name: String,
        channel: u8,
        path: String,
        node_filter: Option<String>,
        attached: Option<(u8, String)>,
        ids: Vec<(u32, bool)>,
        status: &mut String,
    ) {
        let Some(block) = self.replay_blocks.iter_mut().find(|b| b.id == id) else {
            return;
        };
        block.name = name;
        block.channel = channel;
        block.path = path;
        block.node_filter = node_filter;
        block.attached = attached;
        block.ids = ids;
        if block.enabled {
            let dbc = self
                .model_dbs
                .get(block.channel as usize)
                .and_then(|db| db.clone());
            block.load_queue(dbc.as_deref(), self.sim_t_us);
        }
        *status = format!("replay block `{}` updated", block.name);
        self.nodes_dirty = true;
    }

    /// Toggles a block. Enabling loads the queue right away regardless of
    /// the measurement state, so a broken path surfaces now, not silently
    /// at the next start.
    pub(super) fn set_replay_block_enabled(&mut self, id: u64, on: bool, status: &mut String) {
        // The model lookup needs `&self`, the queue edit needs `&mut self`;
        // resolve the node's ids between the two borrows.
        let Some((channel, node)) = self
            .replay_blocks
            .iter()
            .find(|b| b.id == id)
            .map(|b| (b.channel, b.node_filter.clone()))
        else {
            return;
        };
        let node_ids = node
            .as_deref()
            .and_then(|name| self.model_node_tx_ids(channel, name));
        let Some(block) = self.replay_blocks.iter_mut().find(|b| b.id == id) else {
            return;
        };
        block.enabled = on;
        if on {
            let dbc = self
                .model_dbs
                .get(block.channel as usize)
                .and_then(|db| db.clone());
            block.load_queue_with(dbc.as_deref(), node_ids, self.sim_t_us);
            *status = match (&block.last_error, block.enabled) {
                (Some(e), _) => format!("replay block `{}`: {e}", block.name),
                (None, true) => format!(
                    "replay block `{}` on ({} frame(s))",
                    block.name,
                    block.queue_len()
                ),
                (None, false) => format!("replay block `{}` off", block.name),
            };
        } else {
            *status = format!("replay block `{}` off", block.name);
        }
        self.nodes_dirty = true;
    }
    /// 按当前映射把"日志里有什么"换成工程编号，供生成器静音那两份表用。
    /// 不回放的那些（`target` 给 `None`）不进表：它们的帧也进不了环，留着
    /// 只会让一个条目莫名被静音。
    pub(super) fn remap_log_ids(&mut self) {
        use crate::replay_map::LogBusKind;
        let ids: std::collections::HashSet<(u8, u32)> = self
            .log_ids_file
            .iter()
            .filter_map(|(ch, id)| self.replay_bus(LogBusKind::Can, *ch).map(|t| (t, *id)))
            .collect();
        let fr: std::collections::HashSet<(u8, u16)> = self
            .log_fr_ids_file
            .iter()
            .filter_map(|(bus, slot)| self.replay_bus(LogBusKind::Fr, *bus).map(|t| (t, *slot)))
            .collect();
        self.replay_ids = ids;
        self.replay_fr_ids = fr;
    }

    /// Whether a background Analyze scan or progress feed is still open.
    pub(crate) fn replay_scan_active(&self) -> bool {
        self.replay_scan.is_some() || self.replay_progress.is_some()
    }

    /// Applies a finished ID scan. The result is cached even when it arrives
    /// before Start; the current replay applies it immediately when it is the
    /// same file.
    /// Returns true when a background scan result was consumed, so an idle
    /// frontend can publish the new analysis without running a measurement
    /// step.
    pub(crate) fn poll_replay_scan(&mut self) -> bool {
        let mut changed = false;
        let mut updates = Vec::new();
        if let Some(rx) = self.replay_progress.as_ref() {
            while let Ok(update) = rx.try_recv() {
                updates.push(update);
            }
        }
        for (read, total) in updates {
            self.replay_progress_value = Some(if total > 0 {
                read as f64 / total as f64
            } else {
                1.0
            });
            changed = true;
        }
        let Some(result) = self.replay_scan.as_ref().map(|rx| rx.try_recv()) else {
            return changed;
        };
        match result {
            Ok(Some(index)) => {
                if index.path == self.replay_path {
                    self.log_ids_file = index.ids.0.clone();
                    self.log_fr_ids_file = index.ids.1.clone();
                    self.remap_log_ids();
                    self.replay_scan_pending = false;
                }
                self.replay_cache = Some(index);
                self.replay_scan = None;
                self.replay_scan_path.clear();
                self.replay_progress = None;
                self.replay_progress_value = None;
                true
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.replay_scan = None;
                self.replay_scan_path.clear();
                self.replay_scan_pending = false;
                self.replay_progress = None;
                self.replay_progress_value = None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => changed,
        }
    }

    /// Analyze the recording on demand: duration, frame count, channel
    /// numbers and the generator-mute IDs.
    pub(super) fn prepare_replay(&mut self, path: &str, status: &mut String) {
        if !std::path::Path::new(path).is_file() {
            *status = format!("analyze failed: {path} is not a file");
            return;
        }
        self.ensure_replay_index(path);
    }

    fn ensure_replay_index(&mut self, path: &str) {
        self.poll_replay_scan();
        if self
            .replay_cache
            .as_ref()
            .is_some_and(|index| index.matches(path))
        {
            return;
        }
        if self.replay_scan_path == path {
            return;
        }
        // Small logs are cheap to index inline. A large recording indexes in
        // the background so selection and Start stay responsive.
        const SYNC_ID_SCAN_BYTES: u64 = 16 * 1024 * 1024;
        let sync_scan = std::fs::metadata(path)
            .map(|meta| meta.len() <= SYNC_ID_SCAN_BYTES)
            .unwrap_or(true);
        if sync_scan {
            self.replay_cache = ReplayIndex::read(path);
            self.replay_progress = None;
            self.replay_progress_value = None;
        } else {
            let scan_path = path.to_string();
            let (scan_tx, scan_rx) = std::sync::mpsc::channel();
            let (progress_tx, progress_rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = scan_tx.send(ReplayIndex::read_with_progress(
                    &scan_path,
                    Some(progress_tx),
                ));
            });
            self.replay_scan = Some(scan_rx);
            self.replay_scan_path = path.to_string();
            self.replay_progress = Some(progress_rx);
            self.replay_progress_value = Some(0.0);
        }
    }

    pub(super) fn set_replay_generators(&mut self, on: bool, status: &mut String) {
        if self.measuring && matches!(self.mode, Mode::Replay) {
            *status = "stop the replay before changing generator injection".to_string();
            return;
        }
        self.replay_generators = on;
    }

    /// Opens `path` and starts replaying it. File open is the deliberate
    /// blocking cost of a replay start; the ID index is normally warmed when
    /// the log is selected, and otherwise scans in the background.
    pub(super) fn start_replay(
        &mut self,
        path: &str,
        speed: f64,
        fast: bool,
        generators: bool,
        status: &mut String,
    ) {
        let stream = match crate::log::open_stream(std::path::Path::new(path)) {
            Ok(stream) => stream,
            Err(e) => {
                *status = format!("replay failed [{path}]: {e}");
                return;
            }
        };
        self.replay_generators = generators;
        self.replay_path = path.to_string();
        self.log_ids_file.clear();
        self.log_fr_ids_file.clear();
        self.replay_scan_pending = false;
        if self
            .replay_cache
            .as_ref()
            .is_some_and(|index| index.matches(path))
        {
            let index = self.replay_cache.as_ref().expect("checked");
            self.log_ids_file = index.ids.0.clone();
            self.log_fr_ids_file = index.ids.1.clone();
        } else if self.replay_generators {
            self.ensure_replay_index(path);
            if let Some(index) = self
                .replay_cache
                .as_ref()
                .filter(|index| index.matches(path))
            {
                self.log_ids_file = index.ids.0.clone();
                self.log_fr_ids_file = index.ids.1.clone();
            } else if self.replay_scan_path == path {
                self.replay_scan_pending = true;
            }
        }
        self.remap_log_ids();
        let info = stream.describe();
        for recorder in self.recorders_mut() {
            recorder.close();
            recorder.recording = false;
        }
        let mut source = crate::source::replay::ReplaySource::new(stream);
        source.set_speed(speed, fast);
        self.source = Box::new(source);
        self.mode = Mode::Replay;
        self.run_mode = Mode::Replay;
        self.reset_run();
        self.measuring = true;
        self.nodes_start();
        let tag = if info.is_empty() {
            String::new()
        } else {
            format!(" [{info}]")
        };
        *status = if fast {
            format!("replaying{tag} at Fast")
        } else {
            format!("replaying{tag} at {speed}x")
        };
    }
}
