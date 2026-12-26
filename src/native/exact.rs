//! Asynchronous exact-window queries for the Graphic panel.
//!
//! One background worker owns the sparse log index cache and answers
//! `ExactViewKey` requests from the UI. The renderer never blocks: while a
//! new viewport loads it keeps showing the last exact result for that panel
//! (clipped to the new window), then fills points, cursor values and A/B stats
//! from the new full-resolution pass, avoiding blank flicker while dragging or
//! zooming.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::exact::{
    DerivedPrefixSnapshot, ExactContext, ExactRequest, ExactWindow, query_exact_window_cached,
};
use crate::log::time_index::LogTimeIndex;
use crate::observe::SigKey;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ExactViewKey {
    /// Graphic window instance id; used to cancel superseded views of the
    /// same panel without cancelling another panel's independent query.
    pub scope: u32,
    pub path: String,
    pub file_len: u64,
    pub file_modified_ns: u128,
    pub context_signature: u64,
    pub from_us: u64,
    pub to_us: u64,
    pub point_budget: usize,
    pub keys: Vec<SigKey>,
    pub cursors: Vec<u64>,
    pub stats_range: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ExactPanelStatus {
    Loading,
    Exact,
    Partial,
    Unavailable,
    Failed(String),
}

#[derive(Clone, Debug)]
pub(super) struct ExactStale {
    pub key: ExactViewKey,
    pub window: Arc<ExactWindow>,
}

#[derive(Clone, Debug)]
pub(super) enum ExactLookup {
    Ready(Arc<ExactWindow>),
    Loading(Option<ExactStale>),
    Failed(String),
}

struct ExactJob {
    id: u64,
    key: ExactViewKey,
    request: ExactRequest,
    context: Arc<ExactContext>,
    cancel: Arc<AtomicBool>,
}

struct ExactJobResult {
    id: u64,
    key: ExactViewKey,
    result: Result<ExactWindow, String>,
    cancelled: bool,
}

struct CachedIndex {
    key: (String, u64, u128),
    index: Arc<LogTimeIndex>,
}

struct CachedDerivedPrefixes {
    index_key: (String, u64, u128),
    context_signature: u64,
    snapshots: VecDeque<DerivedPrefixSnapshot>,
}

/// File identity used in cache keys so editing/replacing the log rebuilds
/// both the sparse index and exact results.
pub(super) fn file_stamp(path: &str) -> (u64, u128) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_nanos());
    (meta.len(), modified)
}

fn worker(job_rx: Receiver<ExactJob>, result_tx: Sender<ExactJobResult>) {
    let mut indexes: VecDeque<CachedIndex> = VecDeque::new();
    let mut prefixes: VecDeque<CachedDerivedPrefixes> = VecDeque::new();
    while let Ok(job) = job_rx.recv() {
        if job.cancel.load(Ordering::Relaxed) {
            let _ = result_tx.send(ExactJobResult {
                id: job.id,
                key: job.key,
                result: Err("cancelled".to_string()),
                cancelled: true,
            });
            continue;
        }
        let index_key = (
            job.key.path.clone(),
            job.key.file_len,
            job.key.file_modified_ns,
        );
        let cached = indexes
            .iter()
            .find(|entry| entry.key == index_key)
            .map(|entry| Arc::clone(&entry.index));
        let index = if let Some(index) = cached {
            index
        } else {
            match LogTimeIndex::build(&job.key.path) {
                Ok(index) => {
                    let index = Arc::new(index);
                    indexes.push_back(CachedIndex {
                        key: index_key.clone(),
                        index: Arc::clone(&index),
                    });
                    while indexes.len() > 4 {
                        indexes.pop_front();
                    }
                    if job.cancel.load(Ordering::Relaxed) {
                        let _ = result_tx.send(ExactJobResult {
                            id: job.id,
                            key: job.key,
                            result: Err("cancelled".to_string()),
                            cancelled: true,
                        });
                        continue;
                    }
                    index
                }
                Err(error) => {
                    let _ = result_tx.send(ExactJobResult {
                        id: job.id,
                        key: job.key,
                        result: Err(format!("index failed: {error}")),
                        cancelled: false,
                    });
                    continue;
                }
            }
        };
        if !prefixes.iter().any(|entry| {
            entry.index_key == index_key && entry.context_signature == job.key.context_signature
        }) {
            prefixes.push_back(CachedDerivedPrefixes {
                index_key: index_key.clone(),
                context_signature: job.key.context_signature,
                snapshots: VecDeque::new(),
            });
            while prefixes.len() > 4 {
                prefixes.pop_front();
            }
        }
        let snapshots = prefixes
            .iter_mut()
            .find(|entry| {
                entry.index_key == index_key && entry.context_signature == job.key.context_signature
            })
            .map(|entry| &mut entry.snapshots)
            .expect("prefix cache inserted");
        let result = query_exact_window_cached(
            &index,
            &job.context,
            &job.request,
            Some(&job.cancel),
            snapshots,
        );
        let cancelled = job.cancel.load(Ordering::Relaxed)
            || result.as_ref().err().is_some_and(|e| e == "cancelled");
        let _ = result_tx.send(ExactJobResult {
            id: job.id,
            key: job.key,
            result,
            cancelled,
        });
    }
}

#[derive(Default)]
pub(super) struct ExactGraphicState {
    job_tx: Option<Sender<ExactJob>>,
    result_rx: Option<Receiver<ExactJobResult>>,
    next_id: u64,
    pending: HashMap<u64, (ExactViewKey, Arc<AtomicBool>)>,
    cache: VecDeque<(ExactViewKey, Arc<ExactWindow>)>,
    cache_points: usize,
    failures: VecDeque<(ExactViewKey, String)>,
    panel_status: HashMap<u32, ExactPanelStatus>,
    /// Last exact result per panel so dragging/zooming can keep showing the
    /// previous curve while the next viewport loads instead of blinking empty.
    last_ready: HashMap<u32, (ExactViewKey, Arc<ExactWindow>)>,
}

impl ExactGraphicState {
    const CACHE_ENTRIES: usize = 24;
    const CACHE_POINTS: usize = 600_000;
    const FAILURE_ENTRIES: usize = 12;

    fn ensure_worker(&mut self) -> bool {
        if self.job_tx.is_some() {
            return true;
        }
        let (job_tx, job_rx) = channel::<ExactJob>();
        let (result_tx, result_rx) = channel::<ExactJobResult>();
        let spawned = std::thread::Builder::new()
            .name("graphic-exact".to_string())
            .spawn(move || worker(job_rx, result_tx))
            .is_ok();
        if !spawned {
            return false;
        }
        self.job_tx = Some(job_tx);
        self.result_rx = Some(result_rx);
        true
    }

    fn poll(&mut self) {
        let Some(rx) = self.result_rx.as_ref() else {
            return;
        };
        let mut results = Vec::new();
        while let Ok(result) = rx.try_recv() {
            results.push(result);
        }
        for result in results {
            let Some((pending_key, cancel)) = self.pending.remove(&result.id) else {
                continue;
            };
            if result.cancelled || cancel.load(Ordering::Relaxed) {
                continue;
            }
            debug_assert_eq!(pending_key, result.key);
            match result.result {
                Ok(window) => {
                    let window = Arc::new(window);
                    self.last_ready
                        .insert(result.key.scope, (result.key.clone(), Arc::clone(&window)));
                    self.insert_cache(result.key, window);
                }
                Err(error) => {
                    self.failures.retain(|(key, _)| key != &result.key);
                    self.failures.push_back((result.key, error));
                    while self.failures.len() > Self::FAILURE_ENTRIES {
                        self.failures.pop_front();
                    }
                }
            }
        }
    }

    fn insert_cache(&mut self, key: ExactViewKey, window: Arc<ExactWindow>) {
        let points: usize = window
            .series
            .values()
            .map(|series| series.points.len())
            .sum();
        if let Some(index) = self.cache.iter().position(|(entry, _)| entry == &key)
            && let Some((_, old)) = self.cache.remove(index)
        {
            let old_points: usize = old.series.values().map(|series| series.points.len()).sum();
            self.cache_points = self.cache_points.saturating_sub(old_points);
        }
        self.failures.retain(|(entry, _)| entry != &key);
        self.cache.push_back((key, window));
        self.cache_points = self.cache_points.saturating_add(points);
        while self.cache.len() > Self::CACHE_ENTRIES
            || (self.cache_points > Self::CACHE_POINTS && self.cache.len() > 1)
        {
            let Some((_, removed)) = self.cache.pop_front() else {
                break;
            };
            let removed_points: usize = removed
                .series
                .values()
                .map(|series| series.points.len())
                .sum();
            self.cache_points = self.cache_points.saturating_sub(removed_points);
        }
    }

    fn stale_for(&self, key: &ExactViewKey) -> Option<ExactStale> {
        let (stale_key, window) = self.last_ready.get(&key.scope)?;
        (stale_key.path == key.path
            && stale_key.file_len == key.file_len
            && stale_key.file_modified_ns == key.file_modified_ns
            && stale_key.context_signature == key.context_signature)
            .then(|| ExactStale {
                key: stale_key.clone(),
                window: Arc::clone(window),
            })
    }

    pub(super) fn lookup_or_request(
        &mut self,
        key: ExactViewKey,
        request: ExactRequest,
        context: Option<Arc<ExactContext>>,
    ) -> ExactLookup {
        self.poll();
        if let Some((_, window)) = self.cache.iter().find(|(entry, _)| entry == &key) {
            let window = Arc::clone(window);
            self.last_ready
                .insert(key.scope, (key, Arc::clone(&window)));
            return ExactLookup::Ready(window);
        }
        if let Some((_, error)) = self.failures.iter().find(|(entry, _)| entry == &key) {
            return ExactLookup::Failed(error.clone());
        }
        if self.pending.values().any(|(entry, _)| entry == &key) {
            return ExactLookup::Loading(self.stale_for(&key));
        }
        let Some(context) = context else {
            return ExactLookup::Failed("exact decode context unavailable".to_string());
        };
        if !self.ensure_worker() {
            return ExactLookup::Failed("exact worker unavailable".to_string());
        }
        // A newer viewport for the same panel supersedes older in-flight work.
        for (pending_key, cancel) in self.pending.values() {
            if pending_key.scope == key.scope && pending_key != &key {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = ExactJob {
            id,
            key: key.clone(),
            request,
            context,
            cancel: Arc::clone(&cancel),
        };
        if self
            .job_tx
            .as_ref()
            .is_none_or(|sender| sender.send(job).is_err())
        {
            return ExactLookup::Failed("exact worker stopped".to_string());
        }
        self.pending.insert(id, (key.clone(), cancel));
        ExactLookup::Loading(self.stale_for(&key))
    }

    #[cfg(test)]
    pub(super) fn last_ready_window(&self, scope: u32) -> Option<Arc<ExactWindow>> {
        self.last_ready
            .get(&scope)
            .map(|(_, window)| Arc::clone(window))
    }

    pub(super) fn set_panel_status(&mut self, window_id: u32, status: ExactPanelStatus) {
        self.panel_status.insert(window_id, status);
    }

    pub(super) fn panel_status(&self, window_id: u32) -> ExactPanelStatus {
        self.panel_status
            .get(&window_id)
            .cloned()
            .unwrap_or(ExactPanelStatus::Loading)
    }

    pub(super) fn clear(&mut self) {
        for (_, cancel) in self.pending.values() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.pending.clear();
        self.cache.clear();
        self.cache_points = 0;
        self.failures.clear();
        self.panel_status.clear();
        self.last_ready.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::exact::capture_context;

    fn view_key(scope: u32, from_us: u64, to_us: u64) -> ExactViewKey {
        ExactViewKey {
            scope,
            path: "missing-exact-test.asc".to_string(),
            file_len: 0,
            file_modified_ns: 0,
            context_signature: 0,
            from_us,
            to_us,
            point_budget: 100,
            keys: Vec::new(),
            cursors: Vec::new(),
            stats_range: None,
        }
    }

    fn request(from_us: u64, to_us: u64) -> ExactRequest {
        ExactRequest {
            from_us,
            to_us,
            point_budget: 100,
            keys: Vec::new(),
            cursors: Vec::new(),
            stats_range: None,
        }
    }

    #[test]
    fn switching_the_viewport_cancels_the_previous_pending_query() {
        let app = App::headless();
        let context = capture_context(&app).expect("manual headless context");
        let mut state = ExactGraphicState::default();
        let old_cancel = Arc::new(AtomicBool::new(false));
        state
            .pending
            .insert(1, (view_key(7, 0, 100), Arc::clone(&old_cancel)));
        let newer = view_key(7, 200, 300);
        let lookup = state.lookup_or_request(newer, request(200, 300), Some(context));
        assert!(matches!(lookup, ExactLookup::Loading(_)));
        assert!(
            old_cancel.load(Ordering::Relaxed),
            "the superseded viewport is cancelled before the new job starts"
        );
        let other_scope_cancel = Arc::new(AtomicBool::new(false));
        state
            .pending
            .insert(99, (view_key(8, 0, 100), Arc::clone(&other_scope_cancel)));
        let newer_again = view_key(7, 400, 500);
        let _ = state.lookup_or_request(newer_again, request(400, 500), capture_context(&app));
        assert!(
            !other_scope_cancel.load(Ordering::Relaxed),
            "a different Graphic panel keeps its independent query"
        );
        state.clear();
        let remaining: Vec<Arc<AtomicBool>> = state
            .pending
            .values()
            .map(|(_, cancel)| Arc::clone(cancel))
            .collect();
        assert!(remaining.is_empty(), "clear drops every pending job");
    }

    #[test]
    fn loading_viewport_keeps_last_exact_window_for_flicker_free_drag() {
        let mut state = ExactGraphicState::default();
        let old_key = view_key(7, 0, 100);
        let old_window = Arc::new(ExactWindow::default());
        state.insert_cache(old_key.clone(), Arc::clone(&old_window));
        state.last_ready.insert(7, (old_key.clone(), old_window));
        let app = App::headless();
        let lookup = state.lookup_or_request(
            view_key(7, 200, 300),
            request(200, 300),
            capture_context(&app),
        );
        match lookup {
            ExactLookup::Loading(Some(stale)) => {
                assert_eq!(stale.key, old_key);
                assert!(Arc::ptr_eq(&stale.window, &state.last_ready[&7].1));
            }
            other => panic!("expected stale loading window, got {other:?}"),
        }
    }

    #[test]
    fn cancelled_or_stale_results_never_enter_the_cache() {
        let mut state = ExactGraphicState::default();
        let key = view_key(3, 0, 100);
        let (result_tx, result_rx) = channel::<ExactJobResult>();
        state.result_rx = Some(result_rx);
        let cancel = Arc::new(AtomicBool::new(false));
        state.pending.insert(11, (key.clone(), Arc::clone(&cancel)));
        result_tx
            .send(ExactJobResult {
                id: 11,
                key: key.clone(),
                result: Ok(ExactWindow::default()),
                cancelled: true,
            })
            .expect("send cancelled result");
        let cancel = Arc::new(AtomicBool::new(true));
        state.pending.insert(12, (key.clone(), Arc::clone(&cancel)));
        result_tx
            .send(ExactJobResult {
                id: 12,
                key: key.clone(),
                result: Ok(ExactWindow::default()),
                cancelled: false,
            })
            .expect("send stale result");
        state.poll();
        assert!(state.pending.is_empty(), "both jobs are retired");
        assert!(
            state.cache.is_empty(),
            "neither cancelled nor stale result is cached"
        );
        assert!(state.failures.is_empty(), "cancellation is not a failure");
    }
}
