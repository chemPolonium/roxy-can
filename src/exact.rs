//! Exact full-resolution window queries over a recording file.
//!
//! The Graphic overlay keeps a lightweight sampled history for fast live
//! drawing. This module is the truth path used for zoomed windows, cursor
//! readouts, A/B statistics and range exports: it opens the original log near
//! the requested time using a sparse `LogTimeIndex`, decodes only the requested
//! signals with the project's current CAN/FlexRay/Ethernet models, and streams
//! every matching frame once. Rendering gets min/max buckets built from every
//! decoded sample; statistics and cursor values are folded from the same exact
//! pass, so memory stays bounded by the requested point budget instead of the
//! log duration.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::app::App;
use crate::bus::BusCore;
use crate::fr_db::FrDb;
use crate::log::time_index::{LogTimeIndex, open_stream_near};
use crate::model::{ClusterId, Comm, DecodePlan, FrameId, PlanCache, SignalId};
use crate::observe::SigKey;
use crate::replay_map::{LogBusKind, ReplayMap, ReplayTarget};

#[derive(Clone)]
pub(crate) struct ExactContext {
    can_clusters: Vec<ClusterId>,
    can: Vec<Option<CanModel>>,
    fr: BTreeMap<u8, FrModel>,
    eth: BTreeMap<u8, EthModel>,
    fr_clusters: BTreeMap<u8, ClusterId>,
    eth_clusters: BTreeMap<u8, ClusterId>,
    replay_map: ReplayMap,
    eth_length_includes_header: bool,
}

#[derive(Clone)]
struct CanModel {
    cluster: ClusterId,
    comm: Arc<Comm>,
    plans: Arc<PlanCache>,
}

#[derive(Clone)]
struct FrModel {
    cluster: ClusterId,
    comm: Arc<Comm>,
    plans: Arc<PlanCache>,
    db: Arc<FrDb>,
}

#[derive(Clone)]
struct EthModel {
    cluster: ClusterId,
    comm: Arc<Comm>,
    plans: Arc<PlanCache>,
    db: Arc<crate::eth::db::EthDb>,
}

/// Captures immutable decode handles from a manual-drive application. The
/// native host always owns a manual drive; a threaded drive cannot hand out
/// its core by design, so it simply has no exact-query context yet.
pub(crate) fn capture_context(app: &App) -> Option<ExactContext> {
    let core = match &app.drive {
        crate::app::CoreDrive::Manual(lane) => &lane.core,
        crate::app::CoreDrive::Threaded => return None,
    };
    Some(ExactContext::capture(core))
}

impl ExactContext {
    pub(crate) fn capture(core: &BusCore) -> Self {
        let can_clusters = core.can_cluster_ids.clone();
        let mut can = Vec::with_capacity(can_clusters.len());
        for (index, &cluster) in can_clusters.iter().enumerate() {
            let model = core
                .model_comms
                .get(index)
                .and_then(|entry| entry.as_ref())
                .zip(core.model_plans.get(index).and_then(|entry| entry.as_ref()))
                .map(|(comm, plans)| CanModel {
                    cluster,
                    comm: Arc::clone(comm),
                    plans: Arc::clone(plans),
                });
            can.push(model);
        }
        let mut fr = BTreeMap::new();
        for (bus, runtime) in &core.fr_models {
            if let (Some(cluster), Some(db)) =
                (core.fr_cluster_ids.get(bus).copied(), core.fr_dbs.get(bus))
            {
                fr.insert(
                    *bus,
                    FrModel {
                        cluster,
                        comm: Arc::clone(&runtime.comm),
                        plans: Arc::clone(&runtime.plans),
                        db: Arc::clone(db),
                    },
                );
            }
        }
        let mut eth = BTreeMap::new();
        for (bus, runtime) in &core.eth_models {
            if let (Some(cluster), Some(db)) = (
                core.eth_cluster_ids.get(bus).copied(),
                core.eth_dbs.get(bus),
            ) {
                eth.insert(
                    *bus,
                    EthModel {
                        cluster,
                        comm: Arc::clone(&runtime.comm),
                        plans: Arc::clone(&runtime.plans),
                        db: Arc::clone(db),
                    },
                );
            }
        }
        Self {
            can_clusters,
            can,
            fr,
            eth,
            fr_clusters: core.fr_cluster_ids.clone(),
            eth_clusters: core.eth_cluster_ids.clone(),
            replay_map: core.replay_map.clone(),
            eth_length_includes_header: core.eth_length_includes_header,
        }
    }

    /// Cheap cache signature: changes when a model database/plan/runtime is
    /// rebuilt or the replay channel map changes.
    pub(crate) fn signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for model in &self.can {
            if let Some(model) = model {
                (Arc::as_ptr(&model.comm) as usize).hash(&mut hasher);
                (Arc::as_ptr(&model.plans) as usize).hash(&mut hasher);
                model.cluster.0.hash(&mut hasher);
            } else {
                0usize.hash(&mut hasher);
            }
        }
        for (bus, model) in &self.fr {
            bus.hash(&mut hasher);
            (Arc::as_ptr(&model.comm) as usize).hash(&mut hasher);
            (Arc::as_ptr(&model.plans) as usize).hash(&mut hasher);
            (Arc::as_ptr(&model.db) as usize).hash(&mut hasher);
        }
        for (bus, model) in &self.eth {
            bus.hash(&mut hasher);
            (Arc::as_ptr(&model.comm) as usize).hash(&mut hasher);
            (Arc::as_ptr(&model.plans) as usize).hash(&mut hasher);
            (Arc::as_ptr(&model.db) as usize).hash(&mut hasher);
        }
        format!("{:?}", self.replay_map).hash(&mut hasher);
        hasher.finish()
    }

    fn can_bus_for_raw(&self, raw: u8) -> Option<u8> {
        match self.replay_map.target(LogBusKind::Can, raw) {
            ReplayTarget::Same => ((raw as usize) < self.can_clusters.len()).then_some(raw),
            ReplayTarget::Drop => None,
            ReplayTarget::Cluster(cluster) => self
                .can_clusters
                .iter()
                .position(|id| *id == cluster)
                .map(|index| index as u8),
        }
    }

    fn can_bus_for_cluster(&self, cluster: ClusterId) -> Option<u8> {
        self.can_clusters
            .iter()
            .position(|id| *id == cluster)
            .map(|index| index as u8)
    }

    fn fr_bus_for_raw(&self, raw: u8) -> Option<u8> {
        match self.replay_map.target(LogBusKind::Fr, raw) {
            ReplayTarget::Same => self.fr.contains_key(&raw).then_some(raw),
            ReplayTarget::Drop => None,
            ReplayTarget::Cluster(cluster) => self
                .fr_clusters
                .iter()
                .find(|(_, id)| **id == cluster)
                .map(|(bus, _)| *bus)
                .filter(|bus| self.fr.contains_key(bus)),
        }
    }

    fn fr_bus_for_cluster(&self, cluster: ClusterId) -> Option<u8> {
        self.fr_clusters
            .iter()
            .find(|(_, id)| **id == cluster)
            .map(|(bus, _)| *bus)
            .filter(|bus| self.fr.contains_key(bus))
    }

    fn eth_bus_for_raw(&self, raw: u8) -> Option<u8> {
        match self.replay_map.target(LogBusKind::Eth, raw) {
            ReplayTarget::Same => self.eth.contains_key(&raw).then_some(raw),
            ReplayTarget::Drop => None,
            ReplayTarget::Cluster(cluster) => self
                .eth_clusters
                .iter()
                .find(|(_, id)| **id == cluster)
                .map(|(bus, _)| *bus)
                .filter(|bus| self.eth.contains_key(bus)),
        }
    }

    fn eth_bus_for_cluster(&self, cluster: ClusterId) -> Option<u8> {
        self.eth_clusters
            .iter()
            .find(|(_, id)| **id == cluster)
            .map(|(bus, _)| *bus)
            .filter(|bus| self.eth.contains_key(bus))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ExactStats {
    pub min: f64,
    pub max: f64,
    pub avg: f64,
    pub std: f64,
    pub count: usize,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ExactSeries {
    /// Real decoded samples from the exact pass, reduced only to min/max per
    /// rendering bucket when the visible range contains more samples than the
    /// point budget. Timestamps and values are never interpolated.
    pub points: Vec<(u64, f64)>,
    pub stats: Option<ExactStats>,
    pub cursor_values: Vec<Option<f64>>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ExactWindow {
    pub series: HashMap<SigKey, ExactSeries>,
}

#[derive(Clone, Debug)]
pub(crate) struct ExactRequest {
    pub from_us: u64,
    pub to_us: u64,
    pub point_budget: usize,
    pub keys: Vec<SigKey>,
    pub cursors: Vec<u64>,
    /// Inclusive stats range; defaults to the visible window.
    pub stats_range: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Default)]
struct Bucket {
    min: Option<(u64, f64)>,
    max: Option<(u64, f64)>,
}

struct SeriesAcc {
    key: SigKey,
    render: Vec<Bucket>,
    stats_range: (u64, u64),
    stats_min: f64,
    stats_max: f64,
    stats_sum: f64,
    stats_sq: f64,
    stats_count: usize,
    cursor_values: Vec<Option<f64>>,
    cursor_next: usize,
    last_value: Option<f64>,
}

impl SeriesAcc {
    fn new(key: SigKey, stats_range: (u64, u64), buckets: usize, cursors: usize) -> Self {
        Self {
            key,
            render: vec![Bucket::default(); buckets],
            stats_range,
            stats_min: f64::INFINITY,
            stats_max: f64::NEG_INFINITY,
            stats_sum: 0.0,
            stats_sq: 0.0,
            stats_count: 0,
            cursor_values: vec![None; cursors],
            cursor_next: 0,
            last_value: None,
        }
    }

    fn push(&mut self, t_us: u64, value: f64, from_us: u64, to_us: u64, cursors: &[u64]) {
        if !value.is_finite() {
            return;
        }
        while self.cursor_next < cursors.len() && cursors[self.cursor_next] < t_us {
            self.cursor_values[self.cursor_next] = self.last_value;
            self.cursor_next += 1;
        }
        self.last_value = Some(value);
        if t_us >= from_us && t_us <= to_us && !self.render.is_empty() {
            let span = to_us.saturating_sub(from_us).saturating_add(1) as u128;
            let bucket = (((t_us.saturating_sub(from_us)) as u128 * self.render.len() as u128)
                / span)
                .min(self.render.len() as u128 - 1) as usize;
            let entry = &mut self.render[bucket];
            let point = (t_us, value);
            if entry.min.is_none_or(|(_, old)| value < old) {
                entry.min = Some(point);
            }
            if entry.max.is_none_or(|(_, old)| value > old) {
                entry.max = Some(point);
            }
        }
        if t_us >= self.stats_range.0 && t_us <= self.stats_range.1 {
            self.stats_min = self.stats_min.min(value);
            self.stats_max = self.stats_max.max(value);
            self.stats_sum += value;
            self.stats_sq += value * value;
            self.stats_count += 1;
        }
    }

    fn finish(mut self, cursors: &[u64], cursor_order: &[usize]) -> ExactSeries {
        while self.cursor_next < cursors.len() {
            self.cursor_values[self.cursor_next] = self.last_value;
            self.cursor_next += 1;
        }
        let mut ordered = vec![None; cursors.len()];
        for (sorted_index, &original_index) in cursor_order.iter().enumerate() {
            if let (Some(slot), Some(value)) = (
                ordered.get_mut(original_index),
                self.cursor_values.get(sorted_index),
            ) {
                *slot = *value;
            }
        }
        let mut points = Vec::with_capacity(self.render.len().saturating_mul(2));
        for bucket in &self.render {
            let mut pair: Vec<(u64, f64)> = Vec::with_capacity(2);
            if let Some(min) = bucket.min {
                pair.push(min);
            }
            if let Some(max) = bucket.max
                && min_differs(&pair, max)
            {
                pair.push(max);
            }
            pair.sort_by_key(|(t, _)| *t);
            points.extend(pair);
        }
        points.dedup_by_key(|(t, _)| *t);
        // Match the existing Graphic A/B statistic definition (population
        // standard deviation over samples in the inclusive range).
        let stats = (self.stats_count > 0).then(|| {
            let count = self.stats_count;
            let avg = self.stats_sum / count as f64;
            let variance = (self.stats_sq / count as f64 - avg * avg).max(0.0);
            ExactStats {
                min: self.stats_min,
                max: self.stats_max,
                avg,
                std: variance.sqrt(),
                count,
            }
        });
        ExactSeries {
            points,
            stats,
            cursor_values: ordered,
        }
    }
}

fn min_differs(pair: &[(u64, f64)], max: (u64, f64)) -> bool {
    pair.first()
        .is_none_or(|min| min.0 != max.0 || min.1.to_bits() != max.1.to_bits())
}

struct WantedFrame {
    plan: Arc<DecodePlan>,
    wanted: HashSet<SignalId>,
    indices: HashMap<SignalId, Vec<usize>>,
}

struct ExactDecode {
    can: Vec<Option<HashMap<(u32, bool), WantedFrame>>>,
    fr: BTreeMap<u8, HashMap<FrameId, WantedFrame>>,
    eth: BTreeMap<u8, HashMap<FrameId, WantedFrame>>,
    comm_can: Vec<Option<Arc<Comm>>>,
    comm_fr: BTreeMap<u8, Arc<Comm>>,
    comm_eth: BTreeMap<u8, Arc<Comm>>,
}

struct QueryPlan {
    series: Vec<SeriesAcc>,
    resolved: Vec<bool>,
    decode: ExactDecode,
    cursors: Vec<u64>,
    cursor_order: Vec<usize>,
}

fn add_wanted(entry: &mut WantedFrame, signal: SignalId, series_index: usize) {
    entry.wanted.insert(signal);
    entry.indices.entry(signal).or_default().push(series_index);
}

fn build_plan(ctx: &ExactContext, request: &ExactRequest, stats_range: (u64, u64)) -> QueryPlan {
    let buckets = (request.point_budget / 2).max(1);
    let mut cursor_pairs: Vec<(u64, usize)> = request
        .cursors
        .iter()
        .copied()
        .enumerate()
        .map(|(index, time)| (time, index))
        .collect();
    cursor_pairs.sort_by_key(|(time, _)| *time);
    let cursors: Vec<u64> = cursor_pairs.iter().map(|(time, _)| *time).collect();
    let cursor_order: Vec<usize> = cursor_pairs.iter().map(|(_, index)| *index).collect();

    let mut series = Vec::new();
    let mut resolved = Vec::new();
    let mut key_indices = vec![None; request.keys.len()];
    let mut seen: HashMap<SigKey, usize> = HashMap::new();
    for (index, key) in request.keys.iter().enumerate() {
        if let Some(existing) = seen.get(key) {
            key_indices[index] = Some(*existing);
            continue;
        }
        let target = series.len();
        series.push(SeriesAcc::new(
            key.clone(),
            stats_range,
            buckets,
            cursors.len(),
        ));
        resolved.push(false);
        seen.insert(key.clone(), target);
        key_indices[index] = Some(target);
    }

    let mut decode = ExactDecode {
        can: (0..ctx.can.len()).map(|_| None).collect(),
        fr: BTreeMap::new(),
        eth: BTreeMap::new(),
        comm_can: ctx
            .can
            .iter()
            .map(|model| model.as_ref().map(|m| Arc::clone(&m.comm)))
            .collect(),
        comm_fr: ctx
            .fr
            .iter()
            .map(|(bus, m)| (*bus, Arc::clone(&m.comm)))
            .collect(),
        comm_eth: ctx
            .eth
            .iter()
            .map(|(bus, m)| (*bus, Arc::clone(&m.comm)))
            .collect(),
    };

    for (key_pos, key) in request.keys.iter().enumerate() {
        let Some(series_index) = key_indices[key_pos] else {
            continue;
        };
        match key {
            SigKey::Can {
                cluster,
                id,
                ext,
                name,
            } => {
                let Some(bus) = ctx.can_bus_for_cluster(*cluster) else {
                    continue;
                };
                let Some(model) = ctx.can.get(bus as usize).and_then(|m| m.as_ref()) else {
                    continue;
                };
                let Some(frame_id) = model.plans.frame_for_can(*cluster, *id, *ext) else {
                    continue;
                };
                let Some(frame) = model.comm.frames.get(&frame_id) else {
                    continue;
                };
                let Some(signal) = model.comm.signal_by_name(frame, name).into_iter().next() else {
                    continue;
                };
                let Some(plan) = model.plans.get(frame_id) else {
                    continue;
                };
                let entry = decode.can[bus as usize]
                    .get_or_insert_with(HashMap::new)
                    .entry((*id, *ext))
                    .or_insert_with(|| WantedFrame {
                        plan: Arc::clone(plan),
                        wanted: HashSet::new(),
                        indices: HashMap::new(),
                    });
                add_wanted(entry, signal.id, series_index);
                resolved[series_index] = true;
            }
            SigKey::Fr {
                cluster,
                slot,
                name,
            } => {
                let Some(bus) = ctx.fr_bus_for_cluster(*cluster) else {
                    continue;
                };
                let Some(model) = ctx.fr.get(&bus) else {
                    continue;
                };
                let Some(frame_id) = model.plans.frame_for_slot(*cluster, *slot) else {
                    continue;
                };
                let Some(frame) = model.comm.frames.get(&frame_id) else {
                    continue;
                };
                let Some(signal) = model.comm.signal_by_name(frame, name).into_iter().next() else {
                    continue;
                };
                let Some(plan) = model.plans.get(frame_id) else {
                    continue;
                };
                let entry = decode
                    .fr
                    .entry(bus)
                    .or_default()
                    .entry(frame_id)
                    .or_insert_with(|| WantedFrame {
                        plan: Arc::clone(plan),
                        wanted: HashSet::new(),
                        indices: HashMap::new(),
                    });
                add_wanted(entry, signal.id, series_index);
                resolved[series_index] = true;
            }
            SigKey::Eth {
                cluster,
                frame,
                name,
            } => {
                let Some(bus) = ctx.eth_bus_for_cluster(*cluster) else {
                    continue;
                };
                let Some(model) = ctx.eth.get(&bus) else {
                    continue;
                };
                let Some(frame_id) = model.plans.frame_for_name(*cluster, frame) else {
                    continue;
                };
                let Some(comm_frame) = model.comm.frames.get(&frame_id) else {
                    continue;
                };
                let Some(signal) = model
                    .comm
                    .signal_by_name(comm_frame, name)
                    .into_iter()
                    .next()
                else {
                    continue;
                };
                let Some(plan) = model.plans.get(frame_id) else {
                    continue;
                };
                let entry = decode
                    .eth
                    .entry(bus)
                    .or_default()
                    .entry(frame_id)
                    .or_insert_with(|| WantedFrame {
                        plan: Arc::clone(plan),
                        wanted: HashSet::new(),
                        indices: HashMap::new(),
                    });
                add_wanted(entry, signal.id, series_index);
                resolved[series_index] = true;
            }
            SigKey::Derived { .. } => {}
        }
    }
    QueryPlan {
        series,
        resolved,
        decode,
        cursors,
        cursor_order,
    }
}

/// Streams every matching frame from the log viewer's near checkpoint through
/// `stream_to`, decoding only requested signals and passing each physical
/// sample to `on_sample`.
#[allow(clippy::too_many_arguments)]
fn stream_exact<F>(
    index: &LogTimeIndex,
    ctx: &ExactContext,
    decode: &ExactDecode,
    stream_from: u64,
    stream_to: u64,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    mut on_sample: F,
) -> Result<u64, String>
where
    F: FnMut(usize, u64, f64) -> Result<(), String>,
{
    let cancelled = || cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed));
    if cancelled() {
        return Err("cancelled".to_string());
    }
    let _ = stream_from;
    let mut stream = open_stream_near(index, stream_from).map_err(|e| e.to_string())?;
    let mut frames_read = 0u64;
    let mut fr_batch = Vec::new();
    let mut eth_batch = Vec::new();
    loop {
        if cancelled() {
            return Err("cancelled".to_string());
        }
        let can_t = stream.peek_t();
        let fr_t = stream.peek_fr_t();
        let eth_t = stream.peek_eth_t();
        let Some(next_t) = [can_t, fr_t, eth_t].into_iter().flatten().min() else {
            break;
        };
        if next_t > stream_to {
            break;
        }
        if can_t == Some(next_t) {
            let Some(frame) = stream.next_frame() else {
                break;
            };
            frames_read += 1;
            if let Some(bus) = ctx.can_bus_for_raw(frame.channel)
                && let Some(wanted) = decode
                    .can
                    .get(bus as usize)
                    .and_then(|by_frame| by_frame.as_ref())
                    .and_then(|by_frame| by_frame.get(&(frame.id, frame.extended)))
            {
                let len = usize::from(frame.len).min(frame.data.len());
                let decoded = crate::model::decode_payload_only(
                    decode
                        .comm_can
                        .get(bus as usize)
                        .and_then(|comm| comm.as_ref())
                        .expect("wanted can frame has a model"),
                    &wanted.plan,
                    &frame.data[..len],
                    &wanted.wanted,
                );
                for value in decoded {
                    let Some(physical) = value.physical else {
                        continue;
                    };
                    if let Some(indices) = wanted.indices.get(&value.signal) {
                        for &idx in indices {
                            on_sample(idx, frame.t_us, physical)?;
                        }
                    }
                }
            }
        } else if fr_t == Some(next_t) {
            fr_batch.clear();
            stream.poll_fr_rows(next_t, &mut fr_batch);
            for row in fr_batch.drain(..) {
                frames_read += 1;
                let Some(bus) = ctx.fr_bus_for_raw(row.bus) else {
                    continue;
                };
                let Some(model) = ctx.fr.get(&bus) else {
                    continue;
                };
                let Some(frame_ix) = model.db.frame_ix_at(row.slot, row.cycle, row.ab) else {
                    continue;
                };
                let Some(frame_name) = model.db.frame_index(frame_ix).map(|f| f.name.clone())
                else {
                    continue;
                };
                let Some(frame_id) = model.plans.frame_for_name(model.cluster, &frame_name) else {
                    continue;
                };
                let Some(wanted) = decode
                    .fr
                    .get(&bus)
                    .and_then(|by_frame| by_frame.get(&frame_id))
                else {
                    continue;
                };
                let decoded = crate::model::decode_payload_only(
                    decode
                        .comm_fr
                        .get(&bus)
                        .expect("wanted fr frame has a model"),
                    &wanted.plan,
                    &row.payload,
                    &wanted.wanted,
                );
                for value in decoded {
                    let Some(physical) = value.physical else {
                        continue;
                    };
                    if let Some(indices) = wanted.indices.get(&value.signal) {
                        for &idx in indices {
                            on_sample(idx, row.t_us, physical)?;
                        }
                    }
                }
            }
        } else if eth_t == Some(next_t) {
            eth_batch.clear();
            stream.poll_eth_frames(next_t, &mut eth_batch);
            for frame in eth_batch.drain(..) {
                frames_read += 1;
                let Some(bus) = ctx.eth_bus_for_raw(frame.bus) else {
                    continue;
                };
                let Some(model) = ctx.eth.get(&bus) else {
                    continue;
                };
                let flow = crate::eth::db::EthFlow {
                    vlan: frame.vlan,
                    dst: frame.dst,
                    src: frame.src,
                    ethertype: frame.ethertype,
                    payload_len: frame.len(),
                };
                let crate::eth::db::EthMatch::Unique(index) =
                    model.db.match_flow(&flow, ctx.eth_length_includes_header)
                else {
                    continue;
                };
                let Some(frame_name) = model.db.frames.get(index).map(|f| f.name.clone()) else {
                    continue;
                };
                let Some(frame_id) = model.plans.frame_for_name(model.cluster, &frame_name) else {
                    continue;
                };
                let Some(wanted) = decode
                    .eth
                    .get(&bus)
                    .and_then(|by_frame| by_frame.get(&frame_id))
                else {
                    continue;
                };
                let decoded = crate::model::decode_payload_only(
                    decode
                        .comm_eth
                        .get(&bus)
                        .expect("wanted eth frame has a model"),
                    &wanted.plan,
                    &frame.payload,
                    &wanted.wanted,
                );
                for value in decoded {
                    let Some(physical) = value.physical else {
                        continue;
                    };
                    if let Some(indices) = wanted.indices.get(&value.signal) {
                        for &idx in indices {
                            on_sample(idx, frame.t_us, physical)?;
                        }
                    }
                }
            }
        } else {
            break;
        }
    }
    Ok(frames_read)
}

/// Streams the original log and computes an exact window. The sparse index is
/// built by the caller (and cached there) so repeated zooms do not rescan the
/// file header.
pub(crate) fn query_exact_window(
    index: &LogTimeIndex,
    ctx: &ExactContext,
    request: &ExactRequest,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ExactWindow, String> {
    let stats_range = request
        .stats_range
        .unwrap_or((request.from_us, request.to_us));
    let stream_from = request.from_us.min(stats_range.0).min(
        request
            .cursors
            .iter()
            .copied()
            .min()
            .unwrap_or(request.from_us),
    );
    let stream_to = request.to_us.max(stats_range.1).max(
        request
            .cursors
            .iter()
            .copied()
            .max()
            .unwrap_or(request.to_us),
    );
    let QueryPlan {
        mut series,
        resolved,
        decode,
        cursors,
        cursor_order,
    } = build_plan(ctx, request, stats_range);
    // Preserve cursor values before the visible window too: a cursor readout
    // holds the last real decoded sample at or before its time.
    let frames_read = stream_exact(
        index,
        ctx,
        &decode,
        stream_from,
        stream_to,
        cancel,
        |index, t_us, value| {
            series[index].push(t_us, value, request.from_us, request.to_us, &cursors);
            Ok(())
        },
    )?;
    let _ = frames_read;
    let mut result = ExactWindow {
        series: HashMap::new(),
    };
    for (index, acc) in series.into_iter().enumerate() {
        if !resolved[index] {
            continue;
        }
        let key = acc.key.clone();
        result
            .series
            .insert(key, acc.finish(&cursors, &cursor_order));
    }
    Ok(result)
}

fn csv_value(value: f64) -> String {
    let mut text = format!("{value:.6}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

/// Streams exact per-frame samples in `[from, to]` to a wide CSV matching the
/// Graphic range-export shape (`time_s,<signal>...`), but with one row at each
/// actual timestamp where a requested signal changed instead of a thinned
/// 10 ms grid. Unsupported signals are reported rather than silently sampled.
pub(crate) fn export_exact_window_csv(
    index: &LogTimeIndex,
    ctx: &ExactContext,
    request: &ExactRequest,
    labels: &[String],
    path: &str,
) -> Result<(u64, usize), String> {
    use std::io::{BufWriter, Write as _};
    if request.to_us <= request.from_us {
        return Err("range export: cursor B must differ from cursor A".to_string());
    }
    let QueryPlan {
        series,
        resolved,
        decode,
        ..
    } = build_plan(ctx, request, (request.from_us, request.to_us));
    let keys: Vec<SigKey> = series.iter().map(|acc| acc.key.clone()).collect();
    if let Some((index, _)) = resolved.iter().enumerate().find(|(_, ok)| !**ok) {
        return Err(format!(
            "range export: {} has no exact decoder for this recording",
            keys[index].name()
        ));
    }
    if resolved.is_empty() {
        return Err("range export: no visible chart signals".to_string());
    }
    let label_for = |key: &SigKey| -> String {
        labels
            .iter()
            .zip(&request.keys)
            .find(|(_, requested)| *requested == key)
            .map(|(label, _)| label.clone())
            .unwrap_or_else(|| key.name().to_string())
    };
    let columns: Vec<String> = keys.iter().map(label_for).collect();
    let file = std::fs::File::create(path).map_err(|e| format!("export failed: {e}"))?;
    let mut writer = BufWriter::new(file);
    let mut header = String::from("time_s");
    for label in &columns {
        header.push(',');
        header.push_str(&label.replace(',', "_"));
    }
    writeln!(writer, "{header}").map_err(|e| format!("export failed: {e}"))?;
    let mut last_values = vec![None::<f64>; keys.len()];
    let mut row_values = vec![None::<f64>; keys.len()];
    let mut current_t: Option<u64> = None;
    let mut rows = 0u64;
    let flush_row = |writer: &mut BufWriter<std::fs::File>,
                     t_us: u64,
                     row_values: &[Option<f64>],
                     rows: &mut u64|
     -> Result<(), String> {
        let mut line = format!("{:.6}", t_us as f64 / 1e6);
        for value in row_values {
            line.push(',');
            if let Some(value) = value {
                line.push_str(&csv_value(*value));
            }
        }
        writeln!(writer, "{line}").map_err(|e| format!("export failed: {e}"))?;
        *rows += 1;
        Ok(())
    };
    let frames_read = stream_exact(
        index,
        ctx,
        &decode,
        request.from_us,
        request.to_us,
        None,
        |series_index, t_us, value| {
            if t_us < request.from_us || t_us > request.to_us {
                return Ok(());
            }
            if current_t != Some(t_us) {
                if let Some(prev_t) = current_t {
                    flush_row(&mut writer, prev_t, &row_values, &mut rows)?;
                }
                for (slot, last) in row_values.iter_mut().zip(&last_values) {
                    *slot = *last;
                }
                current_t = Some(t_us);
            }
            if let Some(slot) = row_values.get_mut(series_index) {
                *slot = Some(value);
            }
            if let Some(last) = last_values.get_mut(series_index) {
                *last = Some(value);
            }
            Ok(())
        },
    )?;
    if let Some(t_us) = current_t {
        flush_row(&mut writer, t_us, &row_values, &mut rows)?;
    }
    writer.flush().map_err(|e| format!("export failed: {e}"))?;
    let _ = frames_read;
    Ok((rows, keys.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
    use crate::log::AscWriter;

    fn vehicle_key(app: &App) -> SigKey {
        SigKey::Can {
            cluster: app.can_cluster_ids[0],
            id: 0x200,
            ext: false,
            name: "VehicleSpeed".to_string(),
        }
    }

    fn speed_frame(t_us: u64, raw: u16) -> CanFrame {
        let mut frame = CanFrame {
            t_us,
            channel: 0,
            id: 0x200,
            extended: false,
            len: 8,
            data: [0; MAX_CAN_FD_LEN],
            dir: Direction::Rx,
            flags: FrameFlags::NONE,
        };
        frame.data[..2].copy_from_slice(&raw.to_le_bytes());
        frame
    }

    fn temp_path(name: &str) -> String {
        std::env::temp_dir()
            .join(format!("roxy_can_exact_{}_{name}", std::process::id()))
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn exact_asc_window_streams_every_1000hz_frame_and_preserves_cursor_order() {
        let path = temp_path("1000hz.asc");
        {
            let mut writer = AscWriter::new(&path).unwrap();
            // 2.5 s at 1000 Hz: crosses two 1024-frame ASC index checkpoints.
            for i in 0..2500u32 {
                writer
                    .write(&speed_frame(u64::from(i) * 1_000, i as u16))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let app = App::headless();
        let key = vehicle_key(&app);
        let ctx = capture_context(&app).expect("headless app has a context");
        let index = LogTimeIndex::build(&path).expect("ASC time index");
        assert!(
            index.checkpoints.len() >= 3,
            "expected multiple checkpoints, got {}",
            index.checkpoints.len()
        );
        let request = ExactRequest {
            from_us: 500_000,
            to_us: 700_000,
            point_budget: 1_000,
            keys: vec![key.clone()],
            cursors: vec![600_000, 550_500],
            stats_range: Some((500_000, 700_000)),
        };
        let window = query_exact_window(&index, &ctx, &request, None).expect("exact query");
        let series = window.series.get(&key).expect("resolved CAN signal");
        assert_eq!(
            series.points.len(),
            201,
            "budget above sample count keeps all points"
        );
        assert_eq!(series.points.first().map(|(t, _)| *t), Some(500_000));
        assert_eq!(series.points.last().map(|(t, _)| *t), Some(700_000));
        assert_eq!(series.cursor_values, vec![Some(6.0), Some(5.5)]);
        let stats = series.stats.as_ref().expect("exact stats");
        assert_eq!(stats.count, 201);
        assert!((stats.min - 5.0).abs() < 1e-9);
        assert!((stats.max - 7.0).abs() < 1e-9);
        assert!((stats.avg - 6.0).abs() < 1e-9);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn exact_window_keeps_short_peaks_when_render_buckets_are_sparse() {
        let path = temp_path("peak.asc");
        {
            let mut writer = AscWriter::new(&path).unwrap();
            for i in 0..1000u32 {
                let raw = if i == 437 { 50_000 } else { 10_000 };
                writer
                    .write(&speed_frame(u64::from(i) * 1_000, raw as u16))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let app = App::headless();
        let key = vehicle_key(&app);
        let ctx = capture_context(&app).unwrap();
        let index = LogTimeIndex::build(&path).unwrap();
        let request = ExactRequest {
            from_us: 0,
            to_us: 999_000,
            point_budget: 8,
            keys: vec![key.clone()],
            cursors: Vec::new(),
            stats_range: None,
        };
        let window = query_exact_window(&index, &ctx, &request, None).unwrap();
        let series = window.series.get(&key).unwrap();
        let peak = series
            .points
            .iter()
            .map(|(_, v)| *v)
            .fold(f64::MIN, f64::max);
        assert!(
            (peak - 500.0).abs() < 1e-9,
            "peak must survive min/max bucketing: {peak}"
        );
        assert_eq!(
            series.stats.as_ref().map(|s| s.count),
            Some(1000),
            "stats still use all exact samples"
        );
    }

    #[test]
    fn exact_blf_window_uses_container_checkpoints_and_global_rebase() {
        let path = temp_path("window.blf");
        {
            let mut writer = crate::log::blf::BlfWriter::create(&path).unwrap();
            for i in 0..1500u32 {
                writer.write(&speed_frame(100_000 + u64::from(i) * 1_000, i as u16));
            }
            writer.finish().unwrap();
        }
        let app = App::headless();
        let key = vehicle_key(&app);
        let ctx = capture_context(&app).unwrap();
        let index = LogTimeIndex::build(&path).expect("BLF time index");
        assert!(!index.checkpoints.is_empty());
        let request = ExactRequest {
            // 100_000 is the first frame and therefore rebased to t=0.
            from_us: 400_000,
            to_us: 600_000,
            point_budget: 1_000,
            keys: vec![key.clone()],
            cursors: vec![550_000, 500_500],
            stats_range: Some((400_000, 600_000)),
        };
        let window = query_exact_window(&index, &ctx, &request, None).unwrap();
        let series = window.series.get(&key).expect("resolved BLF CAN signal");
        assert_eq!(series.cursor_values, vec![Some(5.5), Some(5.0)]);
        assert_eq!(series.stats.as_ref().map(|s| s.count), Some(201));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn exact_range_export_streams_every_sample_timestamp_and_value() {
        let log = temp_path("export.asc");
        let csv = temp_path("export.csv");
        {
            let mut writer = AscWriter::new(&log).unwrap();
            for i in 0..600u32 {
                writer
                    .write(&speed_frame(u64::from(i) * 1_000, (i * 3) as u16))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let app = App::headless();
        let key = vehicle_key(&app);
        let ctx = capture_context(&app).unwrap();
        let index = LogTimeIndex::build(&log).unwrap();
        let request = ExactRequest {
            from_us: 100_000,
            to_us: 120_000,
            point_budget: 0,
            keys: vec![key.clone()],
            cursors: Vec::new(),
            stats_range: None,
        };
        let (rows, columns) = export_exact_window_csv(
            &index,
            &ctx,
            &request,
            &["CAN1:VehicleSpeed".to_string()],
            &csv,
        )
        .unwrap();
        assert_eq!((rows, columns), (21, 1), "no aligned-grid thinning");
        let text = std::fs::read_to_string(&csv).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("time_s,CAN1:VehicleSpeed"));
        let mut previous = 0.0;
        let mut checked = 0usize;
        for line in lines {
            let (time, value) = line.split_once(',').unwrap();
            let time_s: f64 = time.parse().unwrap();
            let value: f64 = value.parse().unwrap();
            assert!(time_s > previous, "strictly increasing exact timestamps");
            previous = time_s;
            let t_us = (time_s * 1e6).round() as u64;
            let raw = ((t_us / 1_000) * 3) as f64;
            assert!((value - raw * 0.01).abs() < 1e-9, "{line}");
            checked += 1;
        }
        assert_eq!(checked, 21);
        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_file(&csv);
    }

    #[test]
    fn exact_window_preserves_100us_timestamps() {
        let path = temp_path("100us.asc");
        {
            let mut writer = AscWriter::new(&path).unwrap();
            for i in 0..300u32 {
                writer
                    .write(&speed_frame(1_000_000 + u64::from(i) * 100, i as u16))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let app = App::headless();
        let key = vehicle_key(&app);
        let ctx = capture_context(&app).unwrap();
        let index = LogTimeIndex::build(&path).unwrap();
        let request = ExactRequest {
            from_us: 1_005_000,
            to_us: 1_010_000,
            point_budget: 1_000,
            keys: vec![key.clone()],
            cursors: vec![1_005_250, 1_007_050],
            stats_range: Some((1_005_000, 1_010_000)),
        };
        let window = query_exact_window(&index, &ctx, &request, None).unwrap();
        let series = window.series.get(&key).unwrap();
        assert_eq!(series.points.len(), 51, "100 us spacing, inclusive range");
        assert_eq!(series.points[1].0, 1_005_100, "no rounding to milliseconds");
        assert_eq!(series.points.last().map(|p| p.0), Some(1_010_000));
        let [first_cursor, second_cursor] = series.cursor_values.as_slice() else {
            panic!("two cursor values expected");
        };
        assert!((first_cursor.unwrap() - 0.52).abs() < 1e-9);
        assert!((second_cursor.unwrap() - 0.7).abs() < 1e-9);
        assert_eq!(series.stats.as_ref().map(|s| s.count), Some(51));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn interval_slice_uses_same_indexed_stream_and_preserves_raw_frames() {
        let log = temp_path("slice_in.asc");
        let slice = temp_path("slice_out.asc");
        {
            let mut writer = AscWriter::new(&log).unwrap();
            for i in 0..2500u32 {
                writer
                    .write(&speed_frame(u64::from(i) * 1_000, i as u16))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let index = LogTimeIndex::build(&log).unwrap();
        let written =
            crate::log::time_index::slice_log_window(&index, 500_000, 700_000, &slice).unwrap();
        assert_eq!(
            written, 201,
            "inclusive 1000 Hz interval has 201 raw frames"
        );
        let text = std::fs::read_to_string(&slice).unwrap();
        let frames = crate::log::asc::parse_asc(&text);
        assert_eq!(frames.len(), 201);
        assert_eq!(frames.first().map(|f| f.t_us), Some(500_000));
        assert_eq!(frames.last().map(|f| f.t_us), Some(700_000));
        assert_eq!(frames[0].id, 0x200);
        assert_eq!(
            u16::from_le_bytes([frames[0].data[0], frames[0].data[1]]),
            500
        );
        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_file(&slice);
    }
}
