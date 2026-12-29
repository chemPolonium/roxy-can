//! Exact full-resolution window queries over a recording file or the live
//! full-rate subscription histories.
//!
//! Graphic curves, cursor readouts, A/B statistics and range exports all use
//! this module as their only data path. For replay it opens the original log
//! near the requested time using a sparse `LogTimeIndex`, decodes only the
//! requested signals with the project's current CAN/FlexRay/Ethernet models,
//! and streams every matching frame once; for unrecorded/live inputs it reads
//! the full-rate subscription caches and recomputes derived channels from
//! their sources. Rendering gets min/max buckets built from every real sample;
//! statistics and cursor values are folded from the same pass, so memory stays
//! bounded by the requested point budget instead of the log duration. There is
//! no sampled fallback: uncovered history reports unavailable/partial instead
//! of drawing sampled data as exact.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::app::App;
use crate::bus::BusCore;
use crate::can::frame::CanFrame;
use crate::derived::{DerivedDef, DerivedState, DerivedValueSource, Expr};
use crate::fr_db::FrDb;
use crate::log::time_index::{LogTimeIndex, TimeCheckpoint, open_stream_at, open_stream_near};
use crate::model::{ClusterId, Comm, DecodePlan, FrameId, PlanCache, SignalId};
use crate::observe::{SampleCache, Samples, SigKey};
use crate::replay_map::{LogBusKind, ReplayMap, ReplayTarget};

/// One derived definition resolved against the current subscription/model
/// keys, as the core's own sampler sees it.
#[derive(Clone, Debug)]
pub(crate) struct ExactDerivedSpec {
    pub(crate) key: SigKey,
    pub(crate) def: DerivedDef,
    pub(crate) expr: Option<Expr>,
    pub(crate) refs: Vec<String>,
    /// Aligned with `refs`; `None` means the definition has an unresolved
    /// reference and stays on the sampled fallback path.
    pub(crate) sources: Vec<Option<SigKey>>,
}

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
    derived: Vec<ExactDerivedSpec>,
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

impl std::fmt::Debug for ExactContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExactContext")
            .field("can_buses", &self.can.len())
            .field("fr_buses", &self.fr.len())
            .field("eth_buses", &self.eth.len())
            .field("derived", &self.derived.len())
            .finish()
    }
}

/// Captures immutable decode handles. The manual drive reads its local core;
/// the threaded drive returns the context published in the latest snapshot,
/// so the UI never touches the core thread. Shared `Arc` keeps per-frame
/// Graphic reads cheap on the threaded drive.
pub(crate) fn capture_context(app: &App) -> Option<Arc<ExactContext>> {
    match &app.drive {
        crate::app::CoreDrive::Manual(lane) => Some(Arc::new(ExactContext::capture(&lane.core))),
        crate::app::CoreDrive::Threaded => app.snap.exact_context.clone(),
    }
}

impl ExactContext {
    pub(crate) fn can_comm(&self, ch: usize) -> Option<&Arc<Comm>> {
        self.can.get(ch)?.as_ref().map(|model| &model.comm)
    }

    pub(crate) fn fr_comm(&self, bus: u8) -> Option<&Arc<Comm>> {
        self.fr.get(&bus).map(|model| &model.comm)
    }

    pub(crate) fn eth_comm(&self, bus: u8) -> Option<&Arc<Comm>> {
        self.eth.get(&bus).map(|model| &model.comm)
    }

    pub(crate) fn key_bus(&self, key: &SigKey) -> Option<u8> {
        let cluster = key.cluster()?;
        match key {
            SigKey::Can { .. } => self
                .can_clusters
                .iter()
                .position(|id| *id == cluster)
                .map(|index| index as u8),
            SigKey::Fr { .. } => self
                .fr_clusters
                .iter()
                .find(|(_, id)| **id == cluster)
                .map(|(bus, _)| *bus),
            SigKey::Eth { .. } => self
                .eth_clusters
                .iter()
                .find(|(_, id)| **id == cluster)
                .map(|(bus, _)| *bus),
            SigKey::Derived { .. } => None,
        }
    }

    pub(crate) fn can_key(&self, ch: u8, id: u32, ext: bool, name: String) -> SigKey {
        let cluster = self
            .can_clusters
            .get(ch as usize)
            .copied()
            .unwrap_or(ClusterId(0));
        SigKey::can_in(cluster, id, ext, name)
    }

    pub(crate) fn fr_key(&self, bus: u8, slot: u16, frame: String, name: String) -> SigKey {
        let cluster = self.fr_clusters.get(&bus).copied().unwrap_or(ClusterId(0));
        SigKey::fr_in(cluster, slot, frame, name)
    }

    pub(crate) fn eth_key(&self, bus: u8, frame: String, name: String) -> SigKey {
        let cluster = self.eth_clusters.get(&bus).copied().unwrap_or(ClusterId(0));
        SigKey::eth_in(cluster, frame, name)
    }

    pub(crate) fn decode_can_all_values(
        &self,
        frame: &CanFrame,
    ) -> Option<Vec<crate::dbc::DecodedSignal>> {
        let model = self.can.get(frame.channel as usize)?.as_ref()?;
        let cluster = self.can_clusters.get(frame.channel as usize).copied()?;
        let frame_id = model
            .plans
            .frame_for_can(cluster, frame.id, frame.extended)?;
        let plan = model.plans.get(frame_id)?;
        let payload = &frame.data[..frame.len as usize];
        let decoded = crate::model::decode_payload(&model.comm, plan, payload);
        let mut out = Vec::with_capacity(decoded.len());
        for value in decoded {
            if let Some(decoded) = BusCore::model_signal_decoded(&model.comm, value) {
                out.push(decoded);
            }
        }
        Some(out)
    }

    pub(crate) fn decode_fr_all_values(
        &self,
        row: &crate::trace::FrRow,
        frame_ix: usize,
    ) -> Option<Vec<crate::dbc::DecodedSignal>> {
        let model = self.fr.get(&row.bus)?;
        let frame_name = &model.db.frame_index(frame_ix)?.name;
        let cluster = self.fr_clusters.get(&row.bus).copied()?;
        let frame_id = model
            .plans
            .frame_for_name(cluster, frame_name)
            .and_then(|frame| model.comm.frames.get(&frame))?;
        let plan = model.plans.get(frame_id.id)?;
        let decoded = crate::model::decode_payload(&model.comm, plan, &row.payload);
        let mut out = Vec::with_capacity(decoded.len());
        for value in decoded {
            if let Some(decoded) = BusCore::model_signal_decoded(&model.comm, value) {
                out.push(decoded);
            }
        }
        Some(out)
    }

    pub(crate) fn decode_eth_all_values(
        &self,
        bus: u8,
        frame_name: &str,
        payload: &[u8],
    ) -> Option<Vec<crate::dbc::DecodedSignal>> {
        let model = self.eth.get(&bus)?;
        let cluster = self.eth_clusters.get(&bus).copied()?;
        let frame_id = model
            .plans
            .frame_for_name(cluster, frame_name)
            .and_then(|frame| model.comm.frames.get(&frame))?;
        let plan = model.plans.get(frame_id.id)?;
        let decoded = crate::model::decode_payload(&model.comm, plan, payload);
        let mut out = Vec::with_capacity(decoded.len());
        for value in decoded {
            if let Some(decoded) = BusCore::model_signal_decoded(&model.comm, value) {
                out.push(decoded);
            }
        }
        Some(out)
    }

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
            derived: core.exact_derived_specs(),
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
        for derived in &self.derived {
            derived.key.text().hash(&mut hasher);
            derived.def.expression.hash(&mut hasher);
            derived.refs.hash(&mut hasher);
            for source in &derived.sources {
                source.as_ref().map(SigKey::text).hash(&mut hasher);
            }
        }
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
    series_lookup: HashMap<SigKey, usize>,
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
                frame: frame_name,
                name,
                ..
            } => {
                let Some(bus) = ctx.fr_bus_for_cluster(*cluster) else {
                    continue;
                };
                let Some(model) = ctx.fr.get(&bus) else {
                    continue;
                };
                let Some(frame_id) = model.plans.frame_for_name(*cluster, frame_name) else {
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
    let series_lookup: HashMap<SigKey, usize> = series
        .iter()
        .enumerate()
        .map(|(index, acc)| (acc.key.clone(), index))
        .collect();
    QueryPlan {
        series,
        series_lookup,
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
    start_checkpoint: Option<TimeCheckpoint>,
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
    let mut stream = match start_checkpoint {
        Some(checkpoint) => open_stream_at(index, checkpoint).map_err(|e| e.to_string())?,
        None => open_stream_near(index, stream_from).map_err(|e| e.to_string())?,
    };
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

/// One live signal's retained full-update ring, as seen by the UI snapshot.
pub(crate) struct RecentWindowInput<'a> {
    pub key: SigKey,
    pub recent: &'a SampleCache,
    /// True when no sample of this run has been evicted from the ring.
    pub complete: bool,
}

/// Computes an exact window from the retained full-update recent rings of
/// live inputs. Returns only series whose ring covers the whole queried
/// prefix; derived streams stay on the sampled path until the log-backed
/// query can run.
pub(crate) fn query_recent_window(
    request: &ExactRequest,
    inputs: &[RecentWindowInput<'_>],
    context: Option<&ExactContext>,
) -> ExactWindow {
    let stats_range = request
        .stats_range
        .unwrap_or((request.from_us, request.to_us));
    let needed_from = request.from_us.min(stats_range.0).min(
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

    let (derived_specs, raw_deps) = context
        .map(|ctx| collect_derived_specs(ctx, &request.keys))
        .unwrap_or_default();
    let mut all_keys: Vec<SigKey> = Vec::new();
    for key in request.keys.iter().chain(raw_deps.iter()) {
        if !all_keys.contains(key) {
            all_keys.push(key.clone());
        }
    }
    for spec in &derived_specs {
        if !all_keys.contains(&spec.key) {
            all_keys.push(spec.key.clone());
        }
    }
    let series_lookup: HashMap<SigKey, usize> = all_keys
        .iter()
        .enumerate()
        .map(|(index, key)| (key.clone(), index))
        .collect();
    let mut series: Vec<SeriesAcc> = all_keys
        .iter()
        .map(|key| SeriesAcc::new(key.clone(), stats_range, buckets, cursors.len()))
        .collect();
    let mut resolved = vec![false; all_keys.len()];

    // Work out how far back the derived closure has to replay: stateful
    // integral()/lowpass() need the whole ring run, while pure and windowed
    // expressions only need the requested start minus their source lookback.
    let mut info: HashMap<SigKey, (bool, u64)> = HashMap::new();
    for spec in &derived_specs {
        let Some(expr) = spec.expr.as_ref() else {
            continue;
        };
        let mut stateful = false;
        let mut windows = Vec::new();
        analyze_derived_expr(expr, &mut stateful, &mut windows);
        let mut lookback = 0u64;
        for (position, source) in spec.sources.iter().enumerate() {
            let Some(source) = source else {
                continue;
            };
            let (child_stateful, child_lookback) = if matches!(source, SigKey::Derived { .. }) {
                info.get(source).copied().unwrap_or((false, 0))
            } else {
                (false, 0)
            };
            stateful |= child_stateful;
            let reference = spec.refs.get(position).map(String::as_str);
            let window = windows
                .iter()
                .filter(|(name, _)| Some(name.as_str()) == reference)
                .map(|(_, window)| *window)
                .max()
                .unwrap_or(0);
            lookback = lookback.max(window.saturating_add(child_lookback));
        }
        info.insert(spec.key.clone(), (stateful, lookback));
    }
    let mut derived_stateful = false;
    let mut derived_lookback = 0u64;
    for key in &request.keys {
        if let Some(&(stateful, lookback)) = info.get(key) {
            derived_stateful |= stateful;
            derived_lookback = derived_lookback.max(lookback);
        }
    }
    let eval_from = if derived_stateful {
        0
    } else {
        needed_from.saturating_sub(derived_lookback)
    };
    let raw_deps: HashSet<&SigKey> = raw_deps.iter().collect();
    let requested: HashSet<&SigKey> = request.keys.iter().collect();
    for (index, key) in all_keys.iter().enumerate() {
        if matches!(key, SigKey::Derived { .. }) {
            continue;
        }
        let Some(input) = inputs.iter().find(|input| &input.key == key) else {
            continue;
        };
        let (require_complete, earliest) = if raw_deps.contains(key) {
            (derived_stateful, needed_from.min(eval_from))
        } else {
            (false, needed_from)
        };
        resolved[index] = if require_complete {
            input.complete
        } else {
            input.complete
                || input
                    .recent
                    .first_t()
                    .is_some_and(|first| first <= earliest)
        };
    }
    let (nodes, _node_by_key) = if context.is_some() {
        build_derived_nodes(derived_specs, &series_lookup, &mut resolved)
    } else {
        (Vec::new(), HashMap::new())
    };

    for (index, key) in all_keys.iter().enumerate() {
        if matches!(key, SigKey::Derived { .. }) || !resolved[index] || !requested.contains(key) {
            continue;
        }
        let Some(input) = inputs.iter().find(|input| &input.key == key) else {
            continue;
        };
        // Only the visible/stats/cursor span is needed for the requested raw
        // series; chunk binary search avoids rescanning the whole run on every
        // live frame.
        for &(t_us, value) in input.recent.range(needed_from, stream_to) {
            series[index].push(t_us, value, request.from_us, request.to_us, &cursors);
        }
    }

    if !nodes.is_empty() {
        let mut raw_indices: Vec<usize> = nodes
            .iter()
            .flat_map(|node| node.sources.iter())
            .filter_map(|slot| match slot {
                SourceSlot::Raw(index) => Some(*index),
                SourceSlot::Derived(_) => None,
            })
            .collect();
        raw_indices.sort_unstable();
        raw_indices.dedup();
        let mut events: Vec<(u64, usize, f64)> = Vec::new();
        for index in raw_indices {
            let key = &all_keys[index];
            let Some(input) = inputs.iter().find(|input| &input.key == key) else {
                continue;
            };
            let start = if input.complete {
                0
            } else {
                input.recent.first_t().unwrap_or(0)
            };
            for &(t_us, value) in input.recent.range(start, stream_to) {
                events.push((t_us, index, value));
            }
        }
        events.sort_by_key(|(t_us, index, _)| (*t_us, *index));
        let mut buffers = derived_buffers(&nodes, &series);
        let mut states = vec![DerivedState::default(); nodes.len()];
        let mut at = 0usize;
        while at < events.len() {
            let t_us = events[at].0;
            let mut raw = Vec::new();
            while at < events.len() && events[at].0 == t_us {
                raw.push((events[at].1, events[at].2));
                at += 1;
            }
            flush_derived_time(
                t_us,
                &raw,
                &nodes,
                &mut buffers,
                &mut states,
                &mut series,
                request.from_us,
                request.to_us,
                &cursors,
                &mut |_, _, _| {},
            );
        }
    }

    let mut out = ExactWindow::default();
    for (index, acc) in series.into_iter().enumerate() {
        let key = &all_keys[index];
        if !requested.contains(key) || !resolved[index] {
            continue;
        }
        out.series
            .insert(key.clone(), acc.finish(&cursors, &cursor_order));
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SourceSlot {
    Raw(usize),
    Derived(usize),
}

#[derive(Clone)]
struct SampleBuffer {
    points: VecDeque<(u64, f64)>,
    last: Option<(u64, f64)>,
    window_us: u64,
}

impl SampleBuffer {
    fn new(window_us: u64) -> Self {
        Self {
            points: VecDeque::new(),
            last: None,
            window_us,
        }
    }

    fn push(&mut self, t_us: u64, value: f64) {
        self.last = Some((t_us, value));
        if self.window_us == 0 {
            return;
        }
        self.points.push_back((t_us, value));
        let cutoff = t_us.saturating_sub(self.window_us);
        while self.points.front().is_some_and(|(at, _)| *at < cutoff) {
            self.points.pop_front();
        }
    }

    fn value_at(&self, t_us: u64) -> Option<f64> {
        if let Some((last_t, last)) = self.last
            && last_t <= t_us
        {
            return Some(last);
        }
        self.points
            .iter()
            .rev()
            .find(|(at, _)| *at <= t_us)
            .map(|(_, value)| *value)
    }

    fn samples(&self, from_us: u64, to_us: u64) -> Vec<(u64, f64)> {
        self.points
            .iter()
            .copied()
            .filter(|(at, _)| *at >= from_us && *at <= to_us)
            .collect()
    }
}

struct DerivedNode {
    key: SigKey,
    expr: Expr,
    refs: Vec<String>,
    sources: Vec<SourceSlot>,
    target_series: Option<usize>,
}

struct ExactDerivedLookup<'a> {
    buffers: &'a HashMap<SourceSlot, SampleBuffer>,
    nodes: &'a [DerivedNode],
    node_index: usize,
}

impl ExactDerivedLookup<'_> {
    fn source(&self, name: &str) -> Option<SourceSlot> {
        let node = self.nodes.get(self.node_index)?;
        let position = node.refs.iter().position(|candidate| candidate == name)?;
        node.sources.get(position).copied()
    }
}

impl DerivedValueSource for ExactDerivedLookup<'_> {
    fn value_at(&self, name: &str, t_us: u64) -> Option<f64> {
        let slot = self.source(name)?;
        self.buffers.get(&slot)?.value_at(t_us)
    }

    fn samples(&self, name: &str, from_us: u64, to_us: u64) -> Vec<(u64, f64)> {
        let Some(slot) = self.source(name) else {
            return Vec::new();
        };
        self.buffers
            .get(&slot)
            .map(|buffer| buffer.samples(from_us, to_us))
            .unwrap_or_default()
    }
}

fn collect_derived_specs(
    ctx: &ExactContext,
    requested: &[SigKey],
) -> (Vec<ExactDerivedSpec>, HashSet<SigKey>) {
    fn visit(
        ctx: &ExactContext,
        key: &SigKey,
        visiting: &mut HashSet<SigKey>,
        seen: &mut HashSet<SigKey>,
        order: &mut Vec<ExactDerivedSpec>,
        raw_deps: &mut HashSet<SigKey>,
    ) -> bool {
        if seen.contains(key) {
            return true;
        }
        if !visiting.insert(key.clone()) {
            return false;
        }
        let Some(spec) = ctx.derived.iter().find(|spec| &spec.key == key) else {
            visiting.remove(key);
            return false;
        };
        if spec.expr.is_none()
            || spec.sources.len() != spec.refs.len()
            || spec.sources.iter().any(Option::is_none)
        {
            visiting.remove(key);
            return false;
        }
        for source in spec.sources.iter().flatten() {
            match source {
                SigKey::Derived { .. } => {
                    if !visit(ctx, source, visiting, seen, order, raw_deps) {
                        visiting.remove(key);
                        return false;
                    }
                }
                _ => {
                    raw_deps.insert(source.clone());
                }
            }
        }
        visiting.remove(key);
        if seen.insert(key.clone()) {
            order.push(spec.clone());
        }
        true
    }
    let mut visiting = HashSet::new();
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    let mut raw_deps = HashSet::new();
    for key in requested {
        if matches!(key, SigKey::Derived { .. }) {
            let _ = visit(
                ctx,
                key,
                &mut visiting,
                &mut seen,
                &mut order,
                &mut raw_deps,
            );
        }
    }
    (order, raw_deps)
}

fn analyze_derived_expr(expr: &Expr, stateful: &mut bool, windows: &mut Vec<(String, u64)>) {
    match expr {
        Expr::Call(name, args) => {
            if name == "lowpass" || (name == "integral" && args.len() == 1) {
                *stateful = true;
            }
            let window_name = matches!(
                name.as_str(),
                "moving_avg" | "moving_min" | "moving_max" | "moving_rms" | "slope"
            ) || (name == "integral" && args.len() == 2);
            if window_name
                && let (Some(Expr::Ref(reference)), Some(Expr::Num(seconds))) =
                    (args.first(), args.get(1))
                && *seconds > 0.0
                && seconds.is_finite()
            {
                let window_us = (*seconds * 1_000_000.0).round();
                if window_us.is_finite() && window_us > 0.0 {
                    windows.push((reference.clone(), window_us as u64));
                }
            }
            for arg in args {
                analyze_derived_expr(arg, stateful, windows);
            }
        }
        Expr::Neg(inner) => analyze_derived_expr(inner, stateful, windows),
        Expr::Binary(_, left, right) => {
            analyze_derived_expr(left, stateful, windows);
            analyze_derived_expr(right, stateful, windows);
        }
        Expr::Num(_) | Expr::Ref(_) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn flush_derived_time(
    t_us: u64,
    raw_samples: &[(usize, f64)],
    nodes: &[DerivedNode],
    buffers: &mut HashMap<SourceSlot, SampleBuffer>,
    states: &mut [DerivedState],
    series: &mut [SeriesAcc],
    from_us: u64,
    to_us: u64,
    cursors: &[u64],
    on_output: &mut dyn FnMut(usize, u64, f64),
) {
    let mut touched: HashSet<SourceSlot> = HashSet::new();
    for &(raw_index, value) in raw_samples {
        let slot = SourceSlot::Raw(raw_index);
        if let Some(buffer) = buffers.get_mut(&slot) {
            buffer.push(t_us, value);
            touched.insert(slot);
        }
    }
    for (node_index, node) in nodes.iter().enumerate() {
        if !node.sources.iter().any(|slot| touched.contains(slot)) {
            continue;
        }
        let value = {
            let lookup = ExactDerivedLookup {
                buffers,
                nodes,
                node_index,
            };
            crate::derived::eval_with_state(&node.expr, t_us, &lookup, &mut states[node_index])
        };
        if let Some(value) = value {
            let slot = SourceSlot::Derived(node_index);
            if let Some(buffer) = buffers.get_mut(&slot) {
                buffer.push(t_us, value);
                touched.insert(slot);
            }
            if let Some(series_index) = node.target_series {
                series[series_index].push(t_us, value, from_us, to_us, cursors);
                on_output(series_index, t_us, value);
            }
        }
    }
}

fn build_derived_nodes(
    derived_specs: Vec<ExactDerivedSpec>,
    series_lookup: &HashMap<SigKey, usize>,
    resolved: &mut [bool],
) -> (Vec<DerivedNode>, HashMap<SigKey, Option<usize>>) {
    let mut nodes: Vec<DerivedNode> = Vec::new();
    let mut node_by_key: HashMap<SigKey, Option<usize>> = HashMap::new();
    for spec in derived_specs {
        let mut slots = Vec::with_capacity(spec.refs.len());
        let mut supported = spec.expr.is_some() && spec.sources.len() == spec.refs.len();
        if supported {
            for source in &spec.sources {
                let Some(source) = source else {
                    supported = false;
                    break;
                };
                match source {
                    SigKey::Derived { .. } => {
                        let Some(Some(node_index)) = node_by_key.get(source).copied() else {
                            supported = false;
                            break;
                        };
                        slots.push(SourceSlot::Derived(node_index));
                    }
                    _ => {
                        let Some(series_index) = series_lookup.get(source).copied() else {
                            supported = false;
                            break;
                        };
                        if !resolved[series_index] {
                            supported = false;
                            break;
                        }
                        slots.push(SourceSlot::Raw(series_index));
                    }
                }
            }
        }
        if supported {
            let target_series = series_lookup.get(&spec.key).copied();
            if let Some(series_index) = target_series {
                resolved[series_index] = true;
            }
            let node_index = nodes.len();
            nodes.push(DerivedNode {
                key: spec.key.clone(),
                expr: spec.expr.expect("checked above"),
                refs: spec.refs,
                sources: slots,
                target_series,
            });
            node_by_key.insert(spec.key, Some(node_index));
        } else {
            node_by_key.insert(spec.key, None);
        }
    }
    (nodes, node_by_key)
}

fn derived_buffers(
    nodes: &[DerivedNode],
    series: &[SeriesAcc],
) -> HashMap<SourceSlot, SampleBuffer> {
    let mut source_windows: HashMap<SigKey, u64> = HashMap::new();
    for node in nodes {
        let mut stateful = false;
        let mut windows = Vec::new();
        analyze_derived_expr(&node.expr, &mut stateful, &mut windows);
        for (reference, window_us) in windows {
            if let Some(position) = node.refs.iter().position(|name| name == &reference)
                && let Some(slot) = node.sources.get(position)
            {
                let key = match slot {
                    SourceSlot::Raw(series_index) => series[*series_index].key.clone(),
                    SourceSlot::Derived(node_index) => nodes[*node_index].key.clone(),
                };
                source_windows
                    .entry(key)
                    .and_modify(|old| *old = (*old).max(window_us))
                    .or_insert(window_us);
            }
        }
    }
    let mut buffers: HashMap<SourceSlot, SampleBuffer> = HashMap::new();
    for node in nodes {
        for &slot in &node.sources {
            if buffers.contains_key(&slot) {
                continue;
            }
            let key = match slot {
                SourceSlot::Raw(series_index) => series[series_index].key.clone(),
                SourceSlot::Derived(node_index) => nodes[node_index].key.clone(),
            };
            let window_us = source_windows.get(&key).copied().unwrap_or(0);
            buffers.insert(slot, SampleBuffer::new(window_us));
        }
    }
    buffers
}

/// How far before the requested window a derived evaluation must start:
/// `stateful` needs the whole run prefix, while pure expressions only need the
/// current window and window functions need their maximum lookback along the
/// dependency chain.
fn derived_window_requirements(nodes: &[DerivedNode], series: &[SeriesAcc]) -> (bool, u64) {
    fn visit(
        index: usize,
        nodes: &[DerivedNode],
        series: &[SeriesAcc],
        memo: &mut Vec<Option<(bool, u64)>>,
    ) -> (bool, u64) {
        if let Some(answer) = memo[index] {
            return answer;
        }
        let node = &nodes[index];
        let mut stateful = false;
        let mut windows = Vec::new();
        analyze_derived_expr(&node.expr, &mut stateful, &mut windows);
        let mut lookback = 0u64;
        for (position, slot) in node.sources.iter().enumerate() {
            let (child_stateful, child_lookback) = match slot {
                SourceSlot::Raw(_) => (false, 0),
                SourceSlot::Derived(child) => visit(*child, nodes, series, memo),
            };
            stateful |= child_stateful;
            let reference = node.refs.get(position).map(String::as_str);
            let window = windows
                .iter()
                .filter(|(name, _)| Some(name.as_str()) == reference)
                .map(|(_, window)| *window)
                .max()
                .unwrap_or(0);
            lookback = lookback.max(window.saturating_add(child_lookback));
        }
        let _ = series;
        memo[index] = Some((stateful, lookback));
        (stateful, lookback)
    }
    let mut memo = vec![None; nodes.len()];
    let mut stateful = false;
    let mut lookback = 0u64;
    for index in 0..nodes.len() {
        let (node_stateful, node_lookback) = visit(index, nodes, series, &mut memo);
        stateful |= node_stateful;
        lookback = lookback.max(node_lookback);
    }
    (stateful, lookback)
}

/// Derived evaluator state captured at a sparse log checkpoint. Stored by the
/// worker between queries so stateful `integral()`/`lowpass()` windows can
/// resume near the viewport instead of decoding the whole log prefix again.
#[derive(Clone)]
pub(crate) struct DerivedPrefixSnapshot {
    t_us: u64,
    checkpoint: TimeCheckpoint,
    states: HashMap<SigKey, DerivedState>,
    buffers: HashMap<SigKey, SampleBuffer>,
    last_values: HashMap<SigKey, f64>,
}

fn slot_source_key(slot: SourceSlot, series: &[SeriesAcc], nodes: &[DerivedNode]) -> SigKey {
    match slot {
        SourceSlot::Raw(index) => series[index].key.clone(),
        SourceSlot::Derived(index) => nodes[index].key.clone(),
    }
}

fn capture_prefix_snapshot(
    t_us: u64,
    checkpoint: TimeCheckpoint,
    nodes: &[DerivedNode],
    series: &[SeriesAcc],
    states: &[DerivedState],
    buffers: &HashMap<SourceSlot, SampleBuffer>,
) -> DerivedPrefixSnapshot {
    let states = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.key.clone(), states[index].clone()))
        .collect();
    let buffers = buffers
        .iter()
        .map(|(&slot, buffer)| (slot_source_key(slot, series, nodes), buffer.clone()))
        .collect();
    let last_values = series
        .iter()
        .filter_map(|acc| acc.last_value.map(|value| (acc.key.clone(), value)))
        .collect();
    DerivedPrefixSnapshot {
        t_us,
        checkpoint,
        states,
        buffers,
        last_values,
    }
}

fn snapshot_compatible(
    snapshot: &DerivedPrefixSnapshot,
    nodes: &[DerivedNode],
    series: &[SeriesAcc],
    buffers: &HashMap<SourceSlot, SampleBuffer>,
) -> bool {
    for node in nodes {
        if !snapshot.states.contains_key(&node.key) {
            return false;
        }
    }
    for (&slot, buffer) in buffers {
        let key = slot_source_key(slot, series, nodes);
        let Some(saved) = snapshot.buffers.get(&key) else {
            return false;
        };
        if saved.window_us != buffer.window_us {
            return false;
        }
    }
    true
}

fn prefix_checkpoint(index: &LogTimeIndex, needed_from: u64) -> Option<TimeCheckpoint> {
    let count = index
        .checkpoints
        .partition_point(|checkpoint| checkpoint.t_us < needed_from);
    (count > 0).then(|| index.checkpoints[count - 1])
}

/// Streams the original log and computes an exact window. The sparse index is
/// built by the caller (and cached there) so repeated zooms do not rescan the
/// file header.
pub(crate) fn query_exact_window_cached(
    index: &LogTimeIndex,
    ctx: &ExactContext,
    request: &ExactRequest,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    prefix_cache: &mut VecDeque<DerivedPrefixSnapshot>,
) -> Result<ExactWindow, String> {
    let stats_range = request
        .stats_range
        .unwrap_or((request.from_us, request.to_us));
    let (derived_specs, raw_deps) = collect_derived_specs(ctx, &request.keys);
    let mut aug_request = request.clone();
    let mut seen_keys: HashSet<SigKey> = aug_request.keys.iter().cloned().collect();
    for dep in raw_deps {
        if seen_keys.insert(dep.clone()) {
            aug_request.keys.push(dep);
        }
    }
    let QueryPlan {
        mut series,
        series_lookup,
        mut resolved,
        decode,
        cursors,
        cursor_order,
    } = build_plan(ctx, &aug_request, stats_range);
    let output_indices: HashSet<usize> = request
        .keys
        .iter()
        .filter_map(|key| series_lookup.get(key).copied())
        .collect();

    let (nodes, _node_by_key) = build_derived_nodes(derived_specs, &series_lookup, &mut resolved);

    let needed_from = request.from_us.min(stats_range.0).min(
        request
            .cursors
            .iter()
            .copied()
            .min()
            .unwrap_or(request.from_us),
    );
    let (stateful, lookback) = if nodes.is_empty() {
        (false, 0)
    } else {
        derived_window_requirements(&nodes, &series)
    };
    let mut stream_from = if nodes.is_empty() {
        needed_from
    } else if stateful {
        // integral()/lowpass() need every earlier sample to carry state.
        0
    } else {
        // Pure expressions need only the window's held values; window
        // functions start one maximum lookback earlier.
        needed_from.saturating_sub(lookback)
    };
    let stream_to = request.to_us.max(stats_range.1).max(
        request
            .cursors
            .iter()
            .copied()
            .max()
            .unwrap_or(request.to_us),
    );

    if nodes.is_empty() {
        let _frames_read = stream_exact(
            index,
            ctx,
            &decode,
            stream_from,
            stream_to,
            None,
            cancel,
            |series_index, t_us, value| {
                series[series_index].push(t_us, value, request.from_us, request.to_us, &cursors);
                Ok(())
            },
        )?;
    } else {
        let mut buffers = derived_buffers(&nodes, &series);
        let mut states = vec![DerivedState::default(); nodes.len()];
        let snapshot = if stateful {
            prefix_cache
                .iter()
                .filter(|snapshot| {
                    snapshot.t_us < needed_from
                        && snapshot_compatible(snapshot, &nodes, &series, &buffers)
                })
                .max_by_key(|snapshot| snapshot.t_us)
                .cloned()
        } else {
            None
        };
        let mut start_checkpoint = None;
        let mut skip_through = None;
        if let Some(snapshot) = snapshot.as_ref() {
            for (index, node) in nodes.iter().enumerate() {
                if let Some(state) = snapshot.states.get(&node.key) {
                    states[index] = state.clone();
                }
            }
            for (&slot, buffer) in buffers.iter_mut() {
                let key = slot_source_key(slot, &series, &nodes);
                if let Some(saved) = snapshot.buffers.get(&key) {
                    *buffer = saved.clone();
                }
            }
            for acc in &mut series {
                if let Some(value) = snapshot.last_values.get(&acc.key) {
                    acc.push(0, *value, request.from_us, request.to_us, &cursors);
                }
            }
            stream_from = snapshot.t_us;
            start_checkpoint = Some(snapshot.checkpoint);
            skip_through = Some(snapshot.t_us);
        }
        let capture_checkpoint = if stateful && snapshot.is_none() {
            prefix_checkpoint(index, needed_from)
        } else {
            None
        };
        let mut captured: Option<DerivedPrefixSnapshot> = None;
        let mut pending_t: Option<u64> = None;
        let mut pending_raw: Vec<(usize, f64)> = Vec::new();
        let frames_read = stream_exact(
            index,
            ctx,
            &decode,
            stream_from,
            stream_to,
            start_checkpoint,
            cancel,
            |series_index, t_us, value| {
                if skip_through.is_some_and(|limit| t_us <= limit) {
                    return Ok(());
                }
                if let Some(checkpoint) = capture_checkpoint
                    && captured.is_none()
                    && t_us > checkpoint.t_us
                {
                    if let Some(previous) = pending_t.take() {
                        flush_derived_time(
                            previous,
                            &pending_raw,
                            &nodes,
                            &mut buffers,
                            &mut states,
                            &mut series,
                            request.from_us,
                            request.to_us,
                            &cursors,
                            &mut |_, _, _| {},
                        );
                        pending_raw.clear();
                    }
                    captured = Some(capture_prefix_snapshot(
                        checkpoint.t_us,
                        checkpoint,
                        &nodes,
                        &series,
                        &states,
                        &buffers,
                    ));
                }
                series[series_index].push(t_us, value, request.from_us, request.to_us, &cursors);
                if buffers.contains_key(&SourceSlot::Raw(series_index)) {
                    if let Some(previous) = pending_t
                        && previous != t_us
                    {
                        flush_derived_time(
                            previous,
                            &pending_raw,
                            &nodes,
                            &mut buffers,
                            &mut states,
                            &mut series,
                            request.from_us,
                            request.to_us,
                            &cursors,
                            &mut |_, _, _| {},
                        );
                        pending_raw.clear();
                    }
                    pending_t = Some(t_us);
                    pending_raw.push((series_index, value));
                }
                Ok(())
            },
        )?;
        let _ = frames_read;
        if let Some(t_us) = pending_t {
            flush_derived_time(
                t_us,
                &pending_raw,
                &nodes,
                &mut buffers,
                &mut states,
                &mut series,
                request.from_us,
                request.to_us,
                &cursors,
                &mut |_, _, _| {},
            );
        }
        if let Some(checkpoint) = capture_checkpoint
            && captured.is_none()
        {
            captured = Some(capture_prefix_snapshot(
                checkpoint.t_us,
                checkpoint,
                &nodes,
                &series,
                &states,
                &buffers,
            ));
        }
        if let Some(snapshot) = captured {
            prefix_cache.retain(|entry| entry.t_us != snapshot.t_us);
            prefix_cache.push_back(snapshot);
            while prefix_cache.len() > 8 {
                prefix_cache.pop_front();
            }
        }
    }

    let mut result = ExactWindow {
        series: HashMap::new(),
    };
    for (series_index, acc) in series.into_iter().enumerate() {
        if !output_indices.contains(&series_index) || !resolved[series_index] {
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

/// A runtime-only stream (emit_value / SysVar) supplied by its full-rate
/// recent history for range export when the log itself cannot contain it.
/// The history must cover the requested range or export fails rather than
/// silently falling back to sampled data.
pub(crate) struct ExtraCsvColumn<'a> {
    pub key: SigKey,
    pub samples: &'a SampleCache,
    pub complete: bool,
}

struct CsvRows<'w, 's> {
    writer: &'w mut std::io::BufWriter<std::fs::File>,
    last_values: Vec<Option<f64>>,
    row_values: Vec<Option<f64>>,
    current_t: Option<u64>,
    rows: u64,
    extra: Vec<(usize, std::iter::Peekable<Samples<'s>>)>,
}

impl CsvRows<'_, '_> {
    fn flush_current(&mut self) -> Result<(), String> {
        use std::io::Write as _;
        let Some(t_us) = self.current_t.take() else {
            return Ok(());
        };
        let mut line = format!("{:.6}", t_us as f64 / 1e6);
        for value in &self.row_values {
            line.push(',');
            if let Some(value) = value {
                line.push_str(&csv_value(*value));
            }
        }
        writeln!(self.writer, "{line}").map_err(|e| format!("export failed: {e}"))?;
        self.rows += 1;
        Ok(())
    }

    fn apply_time(&mut self, t_us: u64, updates: &[(usize, f64)]) -> Result<(), String> {
        if updates.is_empty() {
            return Ok(());
        }
        if self.current_t != Some(t_us) {
            self.flush_current()?;
            for (slot, last) in self.row_values.iter_mut().zip(&self.last_values) {
                *slot = *last;
            }
            self.current_t = Some(t_us);
        }
        for &(column, value) in updates {
            if let Some(slot) = self.row_values.get_mut(column) {
                *slot = Some(value);
            }
            if let Some(last) = self.last_values.get_mut(column) {
                *last = Some(value);
            }
        }
        Ok(())
    }

    fn drain_extra_before(&mut self, limit: Option<u64>) -> Result<(), String> {
        loop {
            let Some(next_t) = self
                .extra
                .iter_mut()
                .filter_map(|(_, iter)| iter.peek().map(|entry| entry.0))
                .min()
            else {
                return Ok(());
            };
            if limit.is_some_and(|limit| next_t >= limit) {
                return Ok(());
            }
            let mut updates = Vec::new();
            for (column, iter) in &mut self.extra {
                while let Some(entry) = iter.peek() {
                    let (t_us, value) = **entry;
                    if t_us != next_t {
                        break;
                    }
                    iter.next();
                    updates.push((*column, value));
                }
            }
            self.apply_time(next_t, &updates)?;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn flush_csv_time(
    t_us: u64,
    raw_samples: &[(usize, f64)],
    nodes: &[DerivedNode],
    buffers: &mut HashMap<SourceSlot, SampleBuffer>,
    states: &mut [DerivedState],
    series: &mut [SeriesAcc],
    from_us: u64,
    to_us: u64,
    output_slot: &HashMap<usize, usize>,
    csv: &mut CsvRows<'_, '_>,
) -> Result<(), String> {
    let mut produced: Vec<(usize, f64)> = Vec::new();
    flush_derived_time(
        t_us,
        raw_samples,
        nodes,
        buffers,
        states,
        series,
        from_us,
        to_us,
        &[],
        &mut |series_index, _t, value| produced.push((series_index, value)),
    );
    let mut updates: Vec<(usize, f64)> = Vec::new();
    for &(series_index, value) in raw_samples {
        if let Some(&column) = output_slot.get(&series_index) {
            updates.push((column, value));
        }
    }
    for (series_index, value) in produced {
        if let Some(&column) = output_slot.get(&series_index) {
            updates.push((column, value));
        }
    }
    if updates.is_empty() || t_us < from_us || t_us > to_us {
        return Ok(());
    }
    csv.drain_extra_before(Some(t_us))?;
    csv.apply_time(t_us, &updates)
}

/// Streams exact per-frame samples in `[from, to]` to a wide CSV matching the
/// Graphic range-export shape (`time_s,<signal>...`). Exact signals emit a row
/// at every actual timestamp where they change; derived columns are recomputed
/// from exact source samples. Runtime-only synthetic streams come from their
/// full-rate recent history when it covers the range; an uncovered column is
/// an error, never a silent sampled fallback.
pub(crate) fn export_exact_window_csv(
    index: &LogTimeIndex,
    ctx: &ExactContext,
    request: &ExactRequest,
    labels: &[String],
    extra_columns: &[ExtraCsvColumn<'_>],
    path: &str,
) -> Result<(u64, usize, usize), String> {
    use std::io::{BufWriter, Write as _};
    if request.to_us <= request.from_us {
        return Err("range export: cursor B must differ from cursor A".to_string());
    }
    let (derived_specs, raw_deps) = collect_derived_specs(ctx, &request.keys);
    let mut aug_request = request.clone();
    let mut seen_keys: HashSet<SigKey> = aug_request.keys.iter().cloned().collect();
    for dep in raw_deps {
        if seen_keys.insert(dep.clone()) {
            aug_request.keys.push(dep);
        }
    }
    let QueryPlan {
        mut series,
        series_lookup,
        mut resolved,
        decode,
        ..
    } = build_plan(ctx, &aug_request, (request.from_us, request.to_us));
    let (nodes, _node_by_key) = build_derived_nodes(derived_specs, &series_lookup, &mut resolved);
    let mut output_keys: Vec<SigKey> = Vec::new();
    for key in &request.keys {
        if !output_keys.contains(key) {
            output_keys.push(key.clone());
        }
    }
    let output_indices: Vec<usize> = output_keys
        .iter()
        .filter_map(|key| series_lookup.get(key).copied())
        .collect();
    if output_indices.len() != output_keys.len() {
        return Err("range export: no visible chart signals".to_string());
    }
    if output_keys.is_empty() {
        return Err("range export: no visible chart signals".to_string());
    }
    let mut extra_slots: Vec<(usize, &SampleCache)> = Vec::new();
    for (column, key) in output_keys.iter().enumerate() {
        let series_index = output_indices[column];
        if resolved[series_index] {
            continue;
        }
        let Some(extra) = extra_columns.iter().find(|entry| &entry.key == key) else {
            return Err(format!(
                "range export: {} has no exact data for this recording",
                key.name()
            ));
        };
        let covered = extra.complete
            || extra
                .samples
                .first_t()
                .is_some_and(|first| first <= request.from_us);
        if !covered {
            return Err(format!(
                "range export: {} exact history does not cover the range",
                key.name()
            ));
        }
        extra_slots.push((column, extra.samples));
    }
    let label_for = |key: &SigKey| -> String {
        labels
            .iter()
            .zip(&request.keys)
            .find(|(_, requested)| *requested == key)
            .map(|(label, _)| label.clone())
            .unwrap_or_else(|| key.name().to_string())
    };
    let columns: Vec<String> = output_keys
        .iter()
        .map(|key| label_for(key).replace(',', "_"))
        .collect();
    let exact_output_slot: HashMap<usize, usize> = output_indices
        .iter()
        .enumerate()
        .filter_map(|(column, &series_index)| {
            (resolved[series_index] && !extra_slots.iter().any(|(slot, _)| *slot == column))
                .then_some((series_index, column))
        })
        .collect();
    let file = std::fs::File::create(path).map_err(|e| format!("export failed: {e}"))?;
    let mut writer = BufWriter::new(file);
    let mut header = String::from("time_s");
    for label in &columns {
        header.push(',');
        header.push_str(label);
    }
    writeln!(writer, "{header}").map_err(|e| format!("export failed: {e}"))?;
    let mut csv = CsvRows {
        writer: &mut writer,
        last_values: vec![None::<f64>; output_keys.len()],
        row_values: vec![None::<f64>; output_keys.len()],
        current_t: None,
        rows: 0,
        extra: extra_slots
            .iter()
            .map(|&(column, cache)| {
                (
                    column,
                    cache.range(request.from_us, request.to_us).peekable(),
                )
            })
            .collect(),
    };
    if nodes.is_empty() {
        let frames_read = stream_exact(
            index,
            ctx,
            &decode,
            request.from_us,
            request.to_us,
            None,
            None,
            |series_index, t_us, value| {
                if t_us < request.from_us || t_us > request.to_us {
                    return Ok(());
                }
                if let Some(&column) = exact_output_slot.get(&series_index) {
                    csv.drain_extra_before(Some(t_us))?;
                    csv.apply_time(t_us, &[(column, value)])?;
                }
                Ok(())
            },
        )?;
        let _ = frames_read;
    } else {
        let needed_from = request.from_us;
        let (stateful, lookback) = derived_window_requirements(&nodes, &series);
        let stream_from = if stateful {
            0
        } else {
            needed_from.saturating_sub(lookback)
        };
        let mut buffers = derived_buffers(&nodes, &series);
        let mut states = vec![DerivedState::default(); nodes.len()];
        let mut pending_t: Option<u64> = None;
        let mut pending_raw: Vec<(usize, f64)> = Vec::new();
        let frames_read = stream_exact(
            index,
            ctx,
            &decode,
            stream_from,
            request.to_us,
            None,
            None,
            |series_index, t_us, value| {
                if let Some(previous) = pending_t
                    && previous != t_us
                {
                    flush_csv_time(
                        previous,
                        &pending_raw,
                        &nodes,
                        &mut buffers,
                        &mut states,
                        &mut series,
                        request.from_us,
                        request.to_us,
                        &exact_output_slot,
                        &mut csv,
                    )?;
                    pending_raw.clear();
                }
                pending_t = Some(t_us);
                pending_raw.push((series_index, value));
                Ok(())
            },
        )?;
        let _ = frames_read;
        if let Some(t_us) = pending_t {
            flush_csv_time(
                t_us,
                &pending_raw,
                &nodes,
                &mut buffers,
                &mut states,
                &mut series,
                request.from_us,
                request.to_us,
                &exact_output_slot,
                &mut csv,
            )?;
        }
    }
    csv.drain_extra_before(None)?;
    csv.flush_current()?;
    let rows = csv.rows;
    csv.writer
        .flush()
        .map_err(|e| format!("export failed: {e}"))?;
    Ok((rows, output_keys.len(), extra_slots.len()))
}

/// Streams the full-rate live histories for `[from, to]` to the same wide CSV
/// shape as the log-backed exporter. Every requested column must be covered
/// by the retained exact history (raw/synthetic directly, derived recomputed
/// from its source histories); an uncovered window is an error instead of a
/// sampled-grid fallback.
pub(crate) fn export_recent_window_csv(
    request: &ExactRequest,
    inputs: &[RecentWindowInput<'_>],
    context: Option<&ExactContext>,
    labels: &[String],
    path: &str,
) -> Result<(u64, usize), String> {
    use std::io::{BufWriter, Write as _};
    if request.to_us <= request.from_us {
        return Err("range export: cursor B must differ from cursor A".to_string());
    }
    let (derived_specs, raw_deps) = context
        .map(|ctx| collect_derived_specs(ctx, &request.keys))
        .unwrap_or_default();
    let mut all_keys: Vec<SigKey> = Vec::new();
    for key in request.keys.iter().chain(raw_deps.iter()) {
        if !all_keys.contains(key) {
            all_keys.push(key.clone());
        }
    }
    for spec in &derived_specs {
        if !all_keys.contains(&spec.key) {
            all_keys.push(spec.key.clone());
        }
    }
    let series_lookup: HashMap<SigKey, usize> = all_keys
        .iter()
        .enumerate()
        .map(|(index, key)| (key.clone(), index))
        .collect();
    let mut series: Vec<SeriesAcc> = all_keys
        .iter()
        .map(|key| SeriesAcc::new(key.clone(), (request.from_us, request.to_us), 1, 0))
        .collect();
    let mut resolved = vec![false; all_keys.len()];
    let mut info: HashMap<SigKey, (bool, u64)> = HashMap::new();
    for spec in &derived_specs {
        let Some(expr) = spec.expr.as_ref() else {
            continue;
        };
        let mut stateful = false;
        let mut windows = Vec::new();
        analyze_derived_expr(expr, &mut stateful, &mut windows);
        let mut lookback = 0u64;
        for (position, source) in spec.sources.iter().enumerate() {
            let Some(source) = source else {
                continue;
            };
            let (child_stateful, child_lookback) = if matches!(source, SigKey::Derived { .. }) {
                info.get(source).copied().unwrap_or((false, 0))
            } else {
                (false, 0)
            };
            stateful |= child_stateful;
            let reference = spec.refs.get(position).map(String::as_str);
            let window = windows
                .iter()
                .filter(|(name, _)| Some(name.as_str()) == reference)
                .map(|(_, window)| *window)
                .max()
                .unwrap_or(0);
            lookback = lookback.max(window.saturating_add(child_lookback));
        }
        info.insert(spec.key.clone(), (stateful, lookback));
    }
    let mut derived_stateful = false;
    let mut derived_lookback = 0u64;
    for key in &request.keys {
        if let Some(&(stateful, lookback)) = info.get(key) {
            derived_stateful |= stateful;
            derived_lookback = derived_lookback.max(lookback);
        }
    }
    let eval_from = if derived_stateful {
        0
    } else {
        request.from_us.saturating_sub(derived_lookback)
    };
    let raw_deps: HashSet<&SigKey> = raw_deps.iter().collect();
    for (index, key) in all_keys.iter().enumerate() {
        if matches!(key, SigKey::Derived { .. }) {
            continue;
        }
        let Some(input) = inputs.iter().find(|input| &input.key == key) else {
            continue;
        };
        let (require_complete, earliest) = if raw_deps.contains(key) {
            (derived_stateful, request.from_us.min(eval_from))
        } else {
            (false, request.from_us)
        };
        resolved[index] = if require_complete {
            input.complete
        } else {
            input.complete
                || input
                    .recent
                    .first_t()
                    .is_some_and(|first| first <= earliest)
        };
    }
    let (nodes, _node_by_key) = if context.is_some() {
        build_derived_nodes(derived_specs, &series_lookup, &mut resolved)
    } else {
        (Vec::new(), HashMap::new())
    };
    let mut output_keys: Vec<SigKey> = Vec::new();
    for key in &request.keys {
        if !output_keys.contains(key) {
            output_keys.push(key.clone());
        }
    }
    if output_keys.is_empty() {
        return Err("range export: no visible chart signals".to_string());
    }
    let mut output_slot: HashMap<usize, usize> = HashMap::new();
    for (column, key) in output_keys.iter().enumerate() {
        let Some(&series_index) = series_lookup.get(key) else {
            return Err(format!(
                "range export: {} has no exact data for this range",
                key.name()
            ));
        };
        if !resolved[series_index] {
            return Err(format!(
                "range export: {} exact history does not cover the range",
                key.name()
            ));
        }
        output_slot.insert(series_index, column);
    }
    let label_for = |key: &SigKey| -> String {
        labels
            .iter()
            .zip(&request.keys)
            .find(|(_, requested)| *requested == key)
            .map(|(label, _)| label.clone())
            .unwrap_or_else(|| key.name().to_string())
    };
    let columns: Vec<String> = output_keys
        .iter()
        .map(|key| label_for(key).replace(',', "_"))
        .collect();
    let mut events: Vec<(u64, usize, f64)> = Vec::new();
    for (column, key) in output_keys.iter().enumerate() {
        if matches!(key, SigKey::Derived { .. }) {
            continue;
        }
        let Some(input) = inputs.iter().find(|input| &input.key == key) else {
            continue;
        };
        for &(t_us, value) in input.recent.range(request.from_us, request.to_us) {
            events.push((t_us, column, value));
        }
    }
    if !nodes.is_empty() {
        let mut raw_indices: Vec<usize> = nodes
            .iter()
            .flat_map(|node| node.sources.iter())
            .filter_map(|slot| match slot {
                SourceSlot::Raw(index) => Some(*index),
                SourceSlot::Derived(_) => None,
            })
            .collect();
        raw_indices.sort_unstable();
        raw_indices.dedup();
        let mut raw_events: Vec<(u64, usize, f64)> = Vec::new();
        for index in raw_indices {
            let key = &all_keys[index];
            let Some(input) = inputs.iter().find(|input| &input.key == key) else {
                continue;
            };
            let start = if input.complete {
                0
            } else {
                input.recent.first_t().unwrap_or(0)
            };
            for &(t_us, value) in input.recent.range(start, request.to_us) {
                raw_events.push((t_us, index, value));
            }
        }
        raw_events.sort_by_key(|(t_us, index, _)| (*t_us, *index));
        let mut buffers = derived_buffers(&nodes, &series);
        let mut states = vec![DerivedState::default(); nodes.len()];
        let mut at = 0usize;
        while at < raw_events.len() {
            let t_us = raw_events[at].0;
            let mut raw = Vec::new();
            while at < raw_events.len() && raw_events[at].0 == t_us {
                raw.push((raw_events[at].1, raw_events[at].2));
                at += 1;
            }
            let mut produced = Vec::new();
            flush_derived_time(
                t_us,
                &raw,
                &nodes,
                &mut buffers,
                &mut states,
                &mut series,
                request.from_us,
                request.to_us,
                &[],
                &mut |series_index, t_us, value| {
                    if let Some(&column) = output_slot.get(&series_index)
                        && t_us >= request.from_us
                        && t_us <= request.to_us
                    {
                        produced.push((t_us, column, value));
                    }
                },
            );
            events.extend(produced);
        }
    }
    events.sort_by_key(|(t_us, column, _)| (*t_us, *column));
    let file = std::fs::File::create(path).map_err(|e| format!("export failed: {e}"))?;
    let mut writer = BufWriter::new(file);
    let mut header = String::from("time_s");
    for label in &columns {
        header.push(',');
        header.push_str(label);
    }
    writeln!(writer, "{header}").map_err(|e| format!("export failed: {e}"))?;
    let mut last_values = vec![None::<f64>; output_keys.len()];
    let mut row_values = vec![None::<f64>; output_keys.len()];
    let mut current_t: Option<u64> = None;
    let mut rows = 0u64;
    let flush_row = |writer: &mut BufWriter<std::fs::File>,
                     t_us: u64,
                     values: &[Option<f64>],
                     rows: &mut u64|
     -> Result<(), String> {
        let mut line = format!("{:.6}", t_us as f64 / 1e6);
        for value in values {
            line.push(',');
            if let Some(value) = value {
                line.push_str(&csv_value(*value));
            }
        }
        writeln!(writer, "{line}").map_err(|e| format!("export failed: {e}"))?;
        *rows += 1;
        Ok(())
    };
    let mut at = 0usize;
    while at < events.len() {
        let t_us = events[at].0;
        if current_t != Some(t_us) {
            if let Some(previous) = current_t {
                flush_row(&mut writer, previous, &row_values, &mut rows)?;
            }
            for (slot, last) in row_values.iter_mut().zip(&last_values) {
                *slot = *last;
            }
            current_t = Some(t_us);
        }
        while at < events.len() && events[at].0 == t_us {
            let column = events[at].1;
            let value = events[at].2;
            if let Some(slot) = row_values.get_mut(column) {
                *slot = Some(value);
            }
            if let Some(last) = last_values.get_mut(column) {
                *last = Some(value);
            }
            at += 1;
        }
    }
    if let Some(t_us) = current_t {
        flush_row(&mut writer, t_us, &row_values, &mut rows)?;
    }
    writer.flush().map_err(|e| format!("export failed: {e}"))?;
    Ok((rows, output_keys.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
    use crate::log::AscWriter;

    fn query_exact_window(
        index: &LogTimeIndex,
        ctx: &ExactContext,
        request: &ExactRequest,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<ExactWindow, String> {
        let mut cache = VecDeque::new();
        query_exact_window_cached(index, ctx, request, cancel, &mut cache)
    }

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
    fn live_recent_range_export_writes_exact_rows_and_rejects_eviction() {
        let mut app = App::headless();
        let source = vehicle_key(&app);
        app.subscribe_signal(source.clone());
        app.set_derived_defs(vec![crate::derived::DerivedDef {
            id: "double".into(),
            name: "DoubleSpeed".into(),
            expression: "[VehicleSpeed] * 2".into(),
            ..Default::default()
        }]);
        let derived = SigKey::derived("double", "DoubleSpeed");
        let ctx = capture_context(&app).unwrap();
        let mut recent = SampleCache::default();
        for i in 0..301u64 {
            recent.merge(&[(i * 1_000, i as f64 * 0.01)], 1);
        }
        let inputs = [RecentWindowInput {
            key: source.clone(),
            recent: &recent,
            complete: true,
        }];
        let request = ExactRequest {
            from_us: 100_000,
            to_us: 110_000,
            point_budget: 0,
            keys: vec![source, derived],
            cursors: Vec::new(),
            stats_range: None,
        };
        let csv = temp_path("live_export.csv");
        let (rows, columns) = export_recent_window_csv(
            &request,
            &inputs,
            Some(&ctx),
            &[
                "CAN1:VehicleSpeed".to_string(),
                "derived:DoubleSpeed".to_string(),
            ],
            &csv,
        )
        .unwrap();
        assert_eq!((rows, columns), (11, 2));
        let text = std::fs::read_to_string(&csv).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "time_s,CAN1:VehicleSpeed,derived:DoubleSpeed");
        assert_eq!(lines[1], "0.100000,1,2");
        assert_eq!(lines[11], "0.110000,1.1,2.2");
        let _ = std::fs::remove_file(&csv);
        let mut evicted = SampleCache::default();
        for i in 200..301u64 {
            evicted.merge(&[(i * 1_000, i as f64 * 0.01)], 1);
        }
        let uncovered = [RecentWindowInput {
            key: request.keys[0].clone(),
            recent: &evicted,
            complete: false,
        }];
        let err = export_recent_window_csv(
            &request,
            &uncovered,
            Some(&ctx),
            &[
                "CAN1:VehicleSpeed".to_string(),
                "derived:DoubleSpeed".to_string(),
            ],
            &csv,
        )
        .expect_err("evicted live history must not export sampled rows");
        assert!(err.contains("does not cover"), "{err}");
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
        let (rows, columns, extra) = export_exact_window_csv(
            &index,
            &ctx,
            &request,
            &["CAN1:VehicleSpeed".to_string()],
            &[],
            &csv,
        )
        .unwrap();
        assert_eq!(
            (rows, columns, extra),
            (21, 1, 0),
            "no aligned-grid thinning"
        );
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
    fn exact_range_export_recomputes_derived_columns_from_raw_samples() {
        let log = temp_path("derived_export.asc");
        let csv = temp_path("derived_export.csv");
        {
            let mut writer = AscWriter::new(&log).unwrap();
            for i in 0..400u32 {
                writer
                    .write(&speed_frame(u64::from(i) * 1_000, i as u16))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let mut app = App::headless();
        let source = vehicle_key(&app);
        app.subscribe_signal(source.clone());
        app.set_derived_defs(vec![crate::derived::DerivedDef {
            id: "double".into(),
            name: "DoubleSpeed".into(),
            expression: "[VehicleSpeed] * 2".into(),
            ..Default::default()
        }]);
        let derived = SigKey::derived("double", "DoubleSpeed");
        let ctx = capture_context(&app).unwrap();
        let index = LogTimeIndex::build(&log).unwrap();
        let request = ExactRequest {
            from_us: 100_000,
            to_us: 200_000,
            point_budget: 0,
            keys: vec![source.clone(), derived.clone()],
            cursors: Vec::new(),
            stats_range: None,
        };
        let (rows, columns, extra) = export_exact_window_csv(
            &index,
            &ctx,
            &request,
            &[
                "CAN1:VehicleSpeed".to_string(),
                "derived:DoubleSpeed".to_string(),
            ],
            &[],
            &csv,
        )
        .unwrap();
        assert_eq!((rows, columns, extra), (101, 2, 0));
        let text = std::fs::read_to_string(&csv).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines.first().copied(),
            Some("time_s,CAN1:VehicleSpeed,derived:DoubleSpeed")
        );
        assert_eq!(lines.get(1).copied(), Some("0.100000,1,2"));
        assert_eq!(lines.last().copied(), Some("0.200000,2,4"));
        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_file(&csv);
    }

    #[test]
    fn range_export_merges_runtime_columns_and_rejects_uncovered_history() {
        let log = temp_path("mixed_export.asc");
        let csv = temp_path("mixed_export.csv");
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
        let synthetic = SigKey::Can {
            cluster: app.can_cluster_ids[0],
            id: crate::app::EMITTED_ID_BASE | 1,
            ext: false,
            name: "EmitA".to_string(),
        };
        let ctx = capture_context(&app).unwrap();
        let index = LogTimeIndex::build(&log).unwrap();
        let request = ExactRequest {
            from_us: 100_000,
            to_us: 120_000,
            point_budget: 0,
            keys: vec![key.clone(), synthetic.clone()],
            cursors: Vec::new(),
            stats_range: None,
        };
        let mut cache = SampleCache::default();
        cache.merge(&[(110_500, 7.0)], 1);
        let extra = [ExtraCsvColumn {
            key: synthetic.clone(),
            samples: &cache,
            complete: true,
        }];
        let (rows, columns, extra_cols) = export_exact_window_csv(
            &index,
            &ctx,
            &request,
            &["CAN1:VehicleSpeed".to_string(), "emit:EmitA".to_string()],
            &extra,
            &csv,
        )
        .unwrap();
        assert_eq!(
            (rows, columns, extra_cols),
            (22, 2, 1),
            "21 exact events plus one runtime-only timestamp"
        );
        let text = std::fs::read_to_string(&csv).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "time_s,CAN1:VehicleSpeed,emit:EmitA");
        assert_eq!(lines.len(), 23);
        assert_eq!(lines[12], "0.110500,3.3,7");
        assert_eq!(lines[13], "0.111000,3.33,7");
        let only_runtime = ExactRequest {
            keys: vec![synthetic.clone()],
            ..request
        };
        let (rows, columns, extra_cols) = export_exact_window_csv(
            &index,
            &ctx,
            &only_runtime,
            &["emit:EmitA".to_string()],
            &extra,
            &csv,
        )
        .unwrap();
        assert_eq!((rows, columns, extra_cols), (1, 1, 1));
        let uncovered = [ExtraCsvColumn {
            key: synthetic,
            samples: &cache,
            complete: false,
        }];
        let err = export_exact_window_csv(
            &index,
            &ctx,
            &only_runtime,
            &["emit:EmitA".to_string()],
            &uncovered,
            &csv,
        )
        .expect_err("uncovered runtime history is an error, not sampled fallback");
        assert!(err.contains("does not cover"), "{err}");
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
    fn exact_derived_windows_recompute_expression_and_window_history() {
        let path = temp_path("derived.asc");
        {
            let mut writer = AscWriter::new(&path).unwrap();
            for i in 0..400u32 {
                writer
                    .write(&speed_frame(u64::from(i) * 1_000, i as u16))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let mut app = App::headless();
        let source = vehicle_key(&app);
        app.subscribe_signal(source.clone());
        app.set_derived_defs(vec![
            crate::derived::DerivedDef {
                id: "double".into(),
                name: "DoubleSpeed".into(),
                expression: "[VehicleSpeed] * 2".into(),
                ..Default::default()
            },
            crate::derived::DerivedDef {
                id: "avg".into(),
                name: "AvgSpeed".into(),
                expression: "moving_avg([VehicleSpeed], 0.05)".into(),
                ..Default::default()
            },
        ]);
        let ctx = capture_context(&app).unwrap();
        let key = SigKey::derived("double", "DoubleSpeed");
        let index = LogTimeIndex::build(&path).unwrap();
        let request = ExactRequest {
            from_us: 100_000,
            to_us: 200_000,
            point_budget: 1_000,
            keys: vec![key.clone()],
            cursors: vec![150_000],
            stats_range: Some((100_000, 200_000)),
        };
        let window = query_exact_window(&index, &ctx, &request, None).unwrap();
        let series = window.series.get(&key).expect("derived exact series");
        assert_eq!(series.points.len(), 101);
        assert_eq!(series.stats.as_ref().map(|s| s.count), Some(101));
        assert!((series.stats.as_ref().unwrap().min - 2.0).abs() < 1e-9);
        assert!((series.stats.as_ref().unwrap().max - 4.0).abs() < 1e-9);
        assert!((series.cursor_values[0].unwrap() - 3.0).abs() < 1e-9);

        let avg = SigKey::derived("avg", "AvgSpeed");
        let request = ExactRequest {
            from_us: 200_000,
            to_us: 200_000,
            point_budget: 100,
            keys: vec![avg.clone()],
            cursors: vec![200_000],
            stats_range: None,
        };
        let window = query_exact_window(&index, &ctx, &request, None).unwrap();
        let series = window
            .series
            .get(&avg)
            .expect("windowed derived exact series");
        assert!(
            (series.cursor_values[0].unwrap() - 1.75).abs() < 1e-9,
            "50 ms moving average of physical speed 1.50..2.00: {:?}",
            series.cursor_values
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn exact_derived_integral_runs_from_log_start_before_the_viewport() {
        let path = temp_path("derived_integral.asc");
        {
            let mut writer = AscWriter::new(&path).unwrap();
            writer.write(&speed_frame(0, 0)).unwrap();
            writer.write(&speed_frame(1_000_000, 100)).unwrap();
            writer.finish().unwrap();
        }
        let mut app = App::headless();
        let source = vehicle_key(&app);
        app.subscribe_signal(source);
        app.set_derived_defs(vec![crate::derived::DerivedDef {
            id: "area".into(),
            name: "Area".into(),
            expression: "integral([VehicleSpeed])".into(),
            ..Default::default()
        }]);
        let ctx = capture_context(&app).unwrap();
        let key = SigKey::derived("area", "Area");
        let index = LogTimeIndex::build(&path).unwrap();
        let request = ExactRequest {
            from_us: 1_000_000,
            to_us: 1_000_000,
            point_budget: 100,
            keys: vec![key.clone()],
            cursors: vec![1_000_000],
            stats_range: None,
        };
        let window = query_exact_window(&index, &ctx, &request, None).unwrap();
        let series = window.series.get(&key).expect("integral exact series");
        assert!(
            (series.cursor_values[0].unwrap() - 0.5).abs() < 1e-9,
            "trapezoid over 1 s from 0 to 1.0: {:?}",
            series.cursor_values
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn live_recent_derived_windows_match_log_derived_exact_pass() {
        let path = temp_path("live_derived.asc");
        {
            let mut writer = AscWriter::new(&path).unwrap();
            for i in 0..401u32 {
                writer
                    .write(&speed_frame(u64::from(i) * 1_000, i as u16))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let mut app = App::headless();
        let source = vehicle_key(&app);
        app.subscribe_signal(source.clone());
        app.set_derived_defs(vec![
            crate::derived::DerivedDef {
                id: "double".into(),
                name: "DoubleSpeed".into(),
                expression: "[VehicleSpeed] * 2".into(),
                ..Default::default()
            },
            crate::derived::DerivedDef {
                id: "avg".into(),
                name: "AvgSpeed".into(),
                expression: "moving_avg([VehicleSpeed], 0.05)".into(),
                ..Default::default()
            },
            crate::derived::DerivedDef {
                id: "area".into(),
                name: "Area".into(),
                expression: "integral([VehicleSpeed])".into(),
                ..Default::default()
            },
        ]);
        let ctx = capture_context(&app).unwrap();
        let keys: Vec<SigKey> = ["double", "avg", "area"]
            .into_iter()
            .map(|id| {
                let name = match id {
                    "double" => "DoubleSpeed",
                    "avg" => "AvgSpeed",
                    _ => "Area",
                };
                SigKey::derived(id, name)
            })
            .collect();
        let request = ExactRequest {
            from_us: 100_000,
            to_us: 200_000,
            point_budget: 1_000,
            keys: keys.clone(),
            cursors: vec![150_000, 200_000],
            stats_range: Some((100_000, 200_000)),
        };
        let mut recent = SampleCache::default();
        for i in 0..401u64 {
            recent.merge(&[(i * 1_000, i as f64 * 0.01)], 1);
        }
        let inputs = [RecentWindowInput {
            key: source.clone(),
            recent: &recent,
            complete: true,
        }];
        let live = query_recent_window(&request, &inputs, Some(&ctx));
        let index = LogTimeIndex::build(&path).unwrap();
        let logged = query_exact_window(&index, &ctx, &request, None).unwrap();
        for key in &keys {
            let live_series = live.series.get(key).expect("live derived series");
            let log_series = logged.series.get(key).expect("logged derived series");
            assert_eq!(
                live_series.points.len(),
                log_series.points.len(),
                "{key:?} point counts"
            );
            assert_eq!(
                live_series.cursor_values.len(),
                log_series.cursor_values.len()
            );
            for (a, b) in live_series
                .cursor_values
                .iter()
                .zip(&log_series.cursor_values)
            {
                match (a, b) {
                    (Some(a), Some(b)) => {
                        assert!((a - b).abs() < 1e-9, "{key:?}: live cursor {a} vs log {b}")
                    }
                    (None, None) => {}
                    other => panic!("{key:?}: cursor mismatch {other:?}"),
                }
            }
            let live_stats = live_series.stats.as_ref().expect("live stats");
            let log_stats = log_series.stats.as_ref().expect("log stats");
            assert_eq!(live_stats.count, log_stats.count, "{key:?}");
            assert!((live_stats.avg - log_stats.avg).abs() < 1e-9, "{key:?}");
            assert!((live_stats.std - log_stats.std).abs() < 1e-9, "{key:?}");
            assert!((live_stats.min - log_stats.min).abs() < 1e-9, "{key:?}");
            assert!((live_stats.max - log_stats.max).abs() < 1e-9, "{key:?}");
        }

        // An evicted ring cannot reconstruct the stateful integral prefix and
        // must not claim an exact derived column.
        let mut evicted = SampleCache::default();
        for i in 200..401u64 {
            evicted.merge(&[(i * 1_000, i as f64 * 0.01)], 1);
        }
        let inputs = [RecentWindowInput {
            key: source,
            recent: &evicted,
            complete: false,
        }];
        let window = query_recent_window(&request, &inputs, Some(&ctx));
        assert!(
            !window.series.contains_key(&keys[2]),
            "integral needs the complete run prefix"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn live_recent_ring_serves_synthetic_emitted_and_sysvar_streams_exact() {
        let key = SigKey::Can {
            cluster: ClusterId(1),
            id: crate::app::EMITTED_ID_BASE | 7,
            ext: false,
            name: "EmittedSpeed".to_string(),
        };
        let mut recent = SampleCache::default();
        for i in 0..101u64 {
            let t = 1_000_000 + i * 1_000;
            let value = if i == 50 { 100.0 } else { i as f64 };
            recent.merge(&[(t, value)], 1);
        }
        let request = ExactRequest {
            from_us: 1_020_000,
            to_us: 1_060_000,
            point_budget: 1_000,
            keys: vec![key.clone()],
            cursors: vec![1_050_000],
            stats_range: Some((1_020_000, 1_060_000)),
        };
        let input = [RecentWindowInput {
            key: key.clone(),
            recent: &recent,
            complete: true,
        }];
        let window = query_recent_window(&request, &input, None);
        let series = window.series.get(&key).expect("synthetic stream exact");
        assert_eq!(series.points.len(), 41);
        assert_eq!(series.cursor_values[0], Some(100.0));
        assert_eq!(series.stats.as_ref().map(|s| s.max), Some(100.0));
        assert_eq!(series.stats.as_ref().map(|s| s.count), Some(41));
    }

    #[test]
    fn live_recent_ring_window_is_exact_and_reports_ring_coverage() {
        let key = SigKey::can_in(ClusterId(1), 0x100, false, "LiveSpeed");
        let mut recent = SampleCache::default();
        for i in 0..200u64 {
            let t = i * 10_000;
            let value = if i == 125 {
                500.0
            } else {
                10.0 + (i % 5) as f64
            };
            recent.merge(&[(t, value)], 1);
        }
        let request = ExactRequest {
            from_us: 1_000_000,
            to_us: 1_500_000,
            point_budget: 1_000,
            keys: vec![key.clone()],
            cursors: vec![1_250_000, 1_500_000],
            stats_range: None,
        };
        let input = [RecentWindowInput {
            key: key.clone(),
            recent: &recent,
            complete: true,
        }];
        let window = query_recent_window(&request, &input, None);
        let series = window
            .series
            .get(&key)
            .expect("recent ring covers the window");
        assert_eq!(series.points.len(), 51, "every 10 ms sample in the window");
        assert_eq!(
            series.cursor_values[0],
            Some(500.0),
            "spike held at cursor A"
        );
        assert_eq!(series.stats.as_ref().map(|s| s.count), Some(51));
        assert!((series.stats.as_ref().unwrap().max - 500.0).abs() < 1e-9);

        // Once the ring has evicted the prefix needed by the window, it must
        // not claim exact coverage.
        let evicted = SampleCache::default();
        let input = [RecentWindowInput {
            key: key.clone(),
            recent: &evicted,
            complete: false,
        }];
        let window = query_recent_window(&request, &input, None);
        assert!(!window.series.contains_key(&key));
    }

    #[test]
    fn stateful_derived_prefix_cache_reuses_checkpoint_snapshot() {
        let path = temp_path("prefix_cache.asc");
        {
            let mut writer = AscWriter::new(&path).unwrap();
            for i in 0..3000u32 {
                writer
                    .write(&speed_frame(u64::from(i) * 1_000, (i % 500) as u16))
                    .unwrap();
            }
            writer.finish().unwrap();
        }
        let mut app = App::headless();
        let source = vehicle_key(&app);
        app.subscribe_signal(source);
        app.set_derived_defs(vec![crate::derived::DerivedDef {
            id: "area".into(),
            name: "Area".into(),
            expression: "integral([VehicleSpeed])".into(),
            ..Default::default()
        }]);
        let ctx = capture_context(&app).unwrap();
        let key = SigKey::derived("area", "Area");
        let index = LogTimeIndex::build(&path).unwrap();
        let request = ExactRequest {
            from_us: 2_000_000,
            to_us: 2_100_000,
            point_budget: 200,
            keys: vec![key.clone()],
            cursors: vec![2_050_000, 2_100_000],
            stats_range: Some((2_000_000, 2_100_000)),
        };
        let mut cache: VecDeque<DerivedPrefixSnapshot> = VecDeque::new();
        let first = query_exact_window_cached(&index, &ctx, &request, None, &mut cache).unwrap();
        assert_eq!(cache.len(), 1, "stateful prefix captures one snapshot");
        let snapshot = cache.front().unwrap();
        assert!(
            snapshot.t_us > 0 && snapshot.t_us < request.from_us,
            "snapshot sits at a sparse checkpoint before the viewport: {}",
            snapshot.t_us
        );
        let second = query_exact_window_cached(&index, &ctx, &request, None, &mut cache).unwrap();
        assert_eq!(cache.len(), 1, "same checkpoint replaces its snapshot");
        let reference = query_exact_window(&index, &ctx, &request, None).unwrap();
        for window in [&first, &second, &reference] {
            let series = window.series.get(&key).expect("derived series");
            assert_eq!(series.points.len(), 101);
            assert_eq!(series.stats.as_ref().map(|s| s.count), Some(101));
        }
        let a = first.series.get(&key).unwrap();
        let b = second.series.get(&key).unwrap();
        let c = reference.series.get(&key).unwrap();
        assert_eq!(a.points, b.points, "cached resume matches full prefix");
        assert_eq!(a.points, c.points);
        for (x, y) in a.cursor_values.iter().zip(&b.cursor_values) {
            match (x, y) {
                (Some(x), Some(y)) => assert!((x - y).abs() < 1e-9, "{x} vs {y}"),
                (None, None) => {}
                other => panic!("cursor mismatch {other:?}"),
            }
        }
        assert!((a.stats.as_ref().unwrap().avg - c.stats.as_ref().unwrap().avg).abs() < 1e-9);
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
