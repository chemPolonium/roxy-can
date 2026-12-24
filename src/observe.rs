//! The signal-observation model: per-signal sample caches, the subscription
//! statistics that fold samples into min/avg/max, and the Graphics/Data
//! window signal lists that pick what to observe.

use crate::app::{MIN_STRIDE_US, SAMPLE_INTERVAL_US, STRIDE_POINTS_PER_WINDOW};
use crate::model::ClusterId;
use std::sync::Arc;

type Chunk = Arc<Vec<(u64, f64)>>;
type ChunkList = Arc<Vec<Chunk>>;

/// Signal samples, kept ascending by timestamp.
///
/// Storage is chunked so that publishing a snapshot to the UI never
/// copies the whole buffer: sealed chunks are immutable and shared by
/// `Arc` (a clone bumps refcounts), only the live tail is copied, and a
/// tail that outgrows [`SEAL_POINTS`] is sealed by move -- zero point
/// copies. Mutation of a shared chunk goes through `Arc::make_mut`, so
/// the working cache never disturbs a view the UI is still reading.
#[derive(Debug, Default)]
pub struct SampleCache {
    /// The sealed chunk list is itself shared: a published snapshot may hold
    /// the old list while the working cache appends or trims. Cloning the
    /// list would touch every chunk ref on every publish; `Arc::make_mut`
    /// only copies it when a chunk is actually added or dropped.
    chunks: ChunkList,
    tail: Vec<(u64, f64)>,
    total: usize,
}

/// Appends a bucket's min and max in time order, so a thinned series keeps
/// both edges of a spike.
fn push_thin_bucket(out: &mut Vec<(u64, f64)>, lo: (u64, f64), hi: (u64, f64)) {
    if lo.0 <= hi.0 {
        out.push(lo);
        if hi.0 != lo.0 {
            out.push(hi);
        }
    } else {
        out.push(hi);
        out.push(lo);
    }
}

/// Thins any ascending point iterator to at most `cap` points, keeping each
/// bucket's min/max and the newest point. `total` is the iterator length.
fn thin_iter<'a, I>(mut iter: I, total: usize, cap: usize) -> Vec<(u64, f64)>
where
    I: Iterator<Item = &'a (u64, f64)>,
{
    if total <= cap {
        return iter.copied().collect();
    }
    // Always thin across the whole span. Dropping the oldest points when a
    // series is only slightly over the budget made the left part of the
    // curve vanish as the live window crossed the threshold; bucket thinning
    // keeps the span and costs at most one min/max pass.
    let buckets = (cap / 2).max(1);
    let per = total.div_ceil(buckets).max(1);
    let mut out = Vec::with_capacity(cap + 2);
    let mut count = 0usize;
    let mut min: Option<(u64, f64)> = None;
    let mut max: Option<(u64, f64)> = None;
    let mut last: Option<(u64, f64)> = None;
    for &p in iter.by_ref() {
        last = Some(p);
        min = Some(match min {
            Some(m) if m.1 <= p.1 => m,
            _ => p,
        });
        max = Some(match max {
            Some(m) if m.1 >= p.1 => m,
            _ => p,
        });
        count += 1;
        if count == per {
            push_thin_bucket(
                &mut out,
                min.take().expect("one point"),
                max.take().expect("one point"),
            );
            count = 0;
        }
    }
    if let (Some(lo), Some(hi)) = (min, max) {
        push_thin_bucket(&mut out, lo, hi);
    }
    if let Some(last) = last
        && out.last().map(|p| p.0) != Some(last.0)
    {
        out.push(last);
    }
    if out.len() > cap {
        out.drain(..out.len() - cap);
    }
    out
}

/// Live points are promoted into an immutable shared chunk once the tail
/// reaches this size, bounding every publish's copy to one tail.
pub(crate) const SEAL_POINTS: usize = 512;

impl Clone for SampleCache {
    fn clone(&self) -> Self {
        // The chunk list and its chunks are shared, not copied; only the
        // tail (bounded by SEAL_POINTS) is a real copy.
        Self {
            chunks: self.chunks.clone(),
            tail: self.tail.clone(),
            total: self.total,
        }
    }
}

impl SampleCache {
    pub fn len(&self) -> usize {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    #[cfg(test)]
    pub fn first(&self) -> Option<(u64, f64)> {
        if let Some(c) = self.chunks.first() {
            return c.first().copied();
        }
        self.tail.first().copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = &(u64, f64)> {
        self.chunks
            .iter()
            .flat_map(|c| c.iter())
            .chain(self.tail.iter())
    }

    pub fn clear(&mut self) {
        // A published snapshot keeps the old list alive; this cache gets a
        // fresh empty one instead of clearing shared storage in place.
        self.chunks = std::sync::Arc::new(Vec::new());
        self.tail.clear();
        self.total = 0;
    }

    /// Stamp of the newest point, wherever it lives.
    pub fn last_t(&self) -> Option<u64> {
        self.tail
            .last()
            .or_else(|| self.chunks.last().and_then(|c| c.last()))
            .map(|p| p.0)
    }

    /// The oldest sample's timestamp, for a bounded derived backfill start.
    pub fn first_t(&self) -> Option<u64> {
        if let Some(c) = self.chunks.first() {
            return c.first().map(|p| p.0);
        }
        self.tail.first().map(|p| p.0)
    }

    /// Value of the newest point, wherever it lives.
    fn last_value(&self) -> Option<f64> {
        self.tail
            .last()
            .or_else(|| self.chunks.last().and_then(|c| c.last()))
            .map(|p| p.1)
    }

    fn push_point(&mut self, p: (u64, f64)) {
        self.tail.push(p);
        self.total += 1;
        if self.tail.len() >= SEAL_POINTS {
            let sealed = std::sync::Arc::new(std::mem::take(&mut self.tail));
            std::sync::Arc::make_mut(&mut self.chunks).push(sealed);
            self.tail.reserve(SEAL_POINTS);
        }
    }

    /// Replaces the whole contents with an ascending buffer, re-chunked.
    fn install(&mut self, points: Vec<(u64, f64)>) {
        self.total = points.len();
        self.chunks = std::sync::Arc::new(
            points
                .chunks(SEAL_POINTS)
                .map(|c| std::sync::Arc::new(c.to_vec()))
                .collect(),
        );
        self.tail = Vec::new();
    }

    /// Merges an ascending batch, keeping the buffer sorted and rejecting any
    /// candidate that lands within `min_gap` of a point already held -- or of
    /// another accepted candidate. Returns the values it actually took, so the
    /// caller only folds those into its statistics.
    ///
    /// The gap rule matters: a re-delivered frame would otherwise inject a
    /// near-duplicate timestamp whose value differs, so the polyline zig-zags
    /// between the two and the curve reads as a thick band instead of a line.
    #[cfg(test)]
    pub fn merge(&mut self, batch: &[(u64, f64)], min_gap: u64) -> Vec<f64> {
        let gap = min_gap.max(1);
        if batch.is_empty() {
            return Vec::new();
        }
        // The common live/replay case is one point that arrives inside the
        // stride. Reject it before the overlap path: flattening the whole
        // cache to discover that a single point cannot be inserted made a
        // long replay quadratic in its own history.
        if batch.len() == 1
            && let Some(last) = self.last_t()
            && batch[0].0 > last
            && batch[0].0 < last.saturating_add(gap)
        {
            return Vec::new();
        }
        // Fast path: the batch starts beyond everything held, so nothing can
        // collide except its own first element. This is the live sampling
        // path -- append-only, no existing point is touched.
        if self
            .last_t()
            .is_none_or(|last_t| batch[0].0 >= last_t + gap)
        {
            let taken = batch.iter().map(|&(_, v)| v).collect();
            for &p in batch {
                self.push_point(p);
            }
            return taken;
        }
        // Overlap or rewind: flatten, merge, re-chunk. The same O(total)
        // the flat buffer always paid on this path.
        let mut old: Vec<(u64, f64)> = Vec::with_capacity(self.total);
        for c in self.chunks.iter() {
            old.extend_from_slice(c);
        }
        old.extend_from_slice(&self.tail);

        let mut merged: Vec<(u64, f64)> = Vec::with_capacity(old.len() + batch.len());
        let mut taken = Vec::with_capacity(batch.len());
        let mut last_emitted: Option<u64> = None;
        let mut j = 0usize;
        for &(et, ev) in &old {
            while j < batch.len() && batch[j].0 < et {
                let (bt, bv) = batch[j];
                j += 1;
                let after_prev = last_emitted.is_none_or(|lt| bt >= lt + gap);
                let before_next = bt.saturating_add(gap) <= et;
                if after_prev && before_next {
                    merged.push((bt, bv));
                    taken.push(bv);
                    last_emitted = Some(bt);
                }
            }
            merged.push((et, ev));
            last_emitted = Some(et);
        }
        while j < batch.len() {
            let (bt, bv) = batch[j];
            j += 1;
            if last_emitted.is_none_or(|lt| bt >= lt + gap) {
                merged.push((bt, bv));
                taken.push(bv);
                last_emitted = Some(bt);
            }
        }
        self.install(merged);
        taken
    }

    /// Single-point form of [`Self::merge`]. The live sampler feeds one point
    /// per frame, so the append-only case must not allocate a temporary Vec
    /// just to pass a one-element batch through the generic merge path.
    /// Rewind/out-of-order points still take the ordered insert below.
    pub fn push_single(&mut self, t: u64, v: f64, min_gap: u64) -> bool {
        let gap = min_gap.max(1);
        let Some(last) = self.last_t() else {
            self.push_point((t, v));
            return true;
        };
        if t > last && t < last.saturating_add(gap) {
            return false;
        }
        if t >= last.saturating_add(gap) {
            self.push_point((t, v));
            return true;
        }
        // At or before the newest point: reject the common near-duplicate
        // before flattening the cache, then do the same ordered insert rule
        // as `merge(&[(t, v)], gap)`.
        if t == last || t.saturating_add(gap) > last {
            return false;
        }
        let mut old: Vec<(u64, f64)> = Vec::with_capacity(self.total + 1);
        for c in self.chunks.iter() {
            old.extend_from_slice(c);
        }
        old.extend_from_slice(&self.tail);
        let at = old.partition_point(|&(ts, _)| ts < t);
        let after_prev = at == 0 || t >= old[at - 1].0.saturating_add(gap);
        let before_next = at == old.len() || t.saturating_add(gap) <= old[at].0;
        if !(after_prev && before_next) {
            return false;
        }
        old.insert(at, (t, v));
        self.install(old);
        true
    }

    /// Samples inside `[t_from, t_to]`, ascending. This is the only view the
    /// plotter needs: the visible window is a query, not a mutable buffer.
    /// Chunk-level bounds skip whole chunks; only the window's edges pay a
    /// binary search.
    pub fn range(&self, t_from: u64, t_to: u64) -> Samples<'_> {
        let mut segs: Vec<&[(u64, f64)]> = Vec::new();
        let mut remaining = 0usize;
        // Stamps ascend across chunks: skip everything that ends before the
        // window in one binary search instead of walking the whole history
        // on every incremental query.
        let start = self
            .chunks
            .partition_point(|c| c.last().is_none_or(|p| p.0 < t_from));
        for c in self.chunks.iter().skip(start) {
            if c.first().is_some_and(|p| p.0 > t_to) {
                break;
            }
            let lo = c.partition_point(|(t, _)| *t < t_from);
            let hi = c.partition_point(|(t, _)| *t <= t_to);
            if hi > lo {
                segs.push(&c[lo..hi]);
                remaining += hi - lo;
            }
        }
        let lo = self.tail.partition_point(|(t, _)| *t < t_from);
        let hi = self.tail.partition_point(|(t, _)| *t <= t_to);
        if hi > lo {
            segs.push(&self.tail[lo..hi]);
            remaining += hi - lo;
        }
        Samples {
            segs: segs.into_iter(),
            cur: &[],
            remaining,
        }
    }

    /// Value of the most recent sample at or before `t_us`.
    pub fn at(&self, t_us: u64) -> Option<f64> {
        let full = self
            .chunks
            .partition_point(|c| c.last().is_some_and(|p| p.0 <= t_us));
        if full < self.chunks.len() {
            let c = &self.chunks[full];
            let pos = c.partition_point(|&(ts, _)| ts <= t_us);
            if pos > 0 {
                return Some(c[pos - 1].1);
            }
            if full > 0 {
                return self.chunks[full - 1].last().map(|p| p.1);
            }
            return None;
        }
        let pos = self.tail.partition_point(|&(ts, _)| ts <= t_us);
        if pos > 0 {
            return Some(self.tail[pos - 1].1);
        }
        self.chunks.last().and_then(|c| c.last()).map(|p| p.1)
    }

    /// The carried value at the right edge of each of `cols` equal time
    /// columns covering `[from_us, to_us]`. A state strip draws one band per
    /// column, so the last sample in each column is all it can show; walking
    /// the whole window just to overwrite the same column is wasted work.
    pub fn window_columns(&self, from_us: u64, to_us: u64, cols: usize) -> Vec<(u64, f64)> {
        if cols == 0 || to_us <= from_us {
            return Vec::new();
        }
        let span = u128::from(to_us - from_us);
        let mut out = Vec::with_capacity(cols);
        // Edges ascend, so the chunk cursor only moves forward instead of
        // restarting the chunk binary search once per column. Very narrow
        // spans can repeat the same edge across adjacent columns.
        let mut full = 0usize;
        let mut previous_edge: Option<(u64, Option<f64>)> = None;
        for i in 0..cols {
            let edge = if i + 1 == cols {
                to_us
            } else {
                let offset = (u128::from(i as u64 + 1) * span).div_ceil(cols as u128);
                from_us.saturating_add(u64::try_from(offset).unwrap_or(u64::MAX) - 1)
            };
            if let Some((seen_edge, value)) = previous_edge
                && seen_edge == edge
            {
                if let Some(value) = value {
                    out.push((edge, value));
                }
                continue;
            }
            if i == 0 {
                full = self
                    .chunks
                    .partition_point(|c| c.last().is_some_and(|p| p.0 <= edge));
            } else {
                while full < self.chunks.len()
                    && self.chunks[full].last().is_some_and(|p| p.0 <= edge)
                {
                    full += 1;
                }
            }
            let value = if full < self.chunks.len() {
                let c = &self.chunks[full];
                let pos = c.partition_point(|&(ts, _)| ts <= edge);
                if pos > 0 {
                    Some(c[pos - 1].1)
                } else if full > 0 {
                    self.chunks[full - 1].last().map(|p| p.1)
                } else {
                    None
                }
            } else {
                let pos = self.tail.partition_point(|&(ts, _)| ts <= edge);
                if pos > 0 {
                    Some(self.tail[pos - 1].1)
                } else {
                    self.chunks.last().and_then(|c| c.last()).map(|p| p.1)
                }
            };
            if let Some(value) = value {
                out.push((edge, value));
            }
            previous_edge = Some((edge, value));
        }
        out
    }

    /// Drops the oldest samples until at most `cap` remain. Used by the
    /// whole-measurement history budget: the newest data is kept, and the
    /// first part of the run is forgotten only when the memory cap is hit.
    pub fn trim_to(&mut self, cap: usize) {
        let mut excess = self.total.saturating_sub(cap);
        if excess == 0 {
            return;
        }
        // At the cap, a few points arrive every step. Rewriting the shared
        // chunk list for each of those would copy it on every step; waiting
        // for half a seal keeps the overshoot small and makes the copy an
        // occasional event instead. A cache with no sealed chunks is just a
        // short tail, which trims in place for free.
        if excess < SEAL_POINTS / 2 && !self.chunks.is_empty() {
            return;
        }
        let mut drop_chunks = 0;
        let mut drop_points = 0;
        for chunk in self.chunks.iter() {
            if drop_points + chunk.len() > excess {
                break;
            }
            drop_points += chunk.len();
            drop_chunks += 1;
        }
        if drop_chunks > 0 {
            let chunks = std::sync::Arc::make_mut(&mut self.chunks);
            chunks.drain(..drop_chunks);
            self.total -= drop_points;
            excess -= drop_points;
        }
        if excess > 0 {
            if let Some(head) = std::sync::Arc::make_mut(&mut self.chunks).first_mut() {
                let stale = excess.min(head.len());
                let head = std::sync::Arc::make_mut(head);
                head.drain(..stale);
                self.total -= stale;
            } else {
                let stale = excess.min(self.tail.len());
                self.tail.drain(..stale);
                self.total -= stale;
            }
        }
    }

    /// Display thinning for one visible time range.
    pub fn range_thin(&self, from_us: u64, to_us: u64, cap: usize) -> Vec<(u64, f64)> {
        let range = self.range(from_us, to_us);
        let total = range.len();
        thin_iter(range, total, cap)
    }

    /// Drops the oldest samples until what remains fits inside `span_us` of the
    /// newest point.
    #[cfg(test)]
    pub fn trim_oldest(&mut self, span_us: u64) {
        let Some(horizon) = self.last_t().map(|newest| newest.saturating_sub(span_us)) else {
            return;
        };
        let mut drop_chunks = 0;
        let mut drop_points = 0;
        while let Some(chunk) = self.chunks.get(drop_chunks) {
            if !chunk.last().is_some_and(|p| p.0 < horizon) {
                break;
            }
            drop_points += chunk.len();
            drop_chunks += 1;
        }
        if drop_chunks > 0 {
            let chunks = std::sync::Arc::make_mut(&mut self.chunks);
            chunks.drain(..drop_chunks);
            self.total -= drop_points;
        }
        if let Some(c) = std::sync::Arc::make_mut(&mut self.chunks).first_mut() {
            let stale = c.partition_point(|(t, _)| *t < horizon);
            if stale > 0 {
                // COW: a published view may still hold this chunk.
                let c = std::sync::Arc::make_mut(c);
                c.drain(..stale);
                self.total -= stale;
            }
            return;
        }
        let stale = self.tail.partition_point(|(t, _)| *t < horizon);
        if stale > 0 {
            self.tail.drain(..stale);
            self.total -= stale;
        }
    }
}

/// One ascending window of samples, borrowed from a [`SampleCache`]'s
/// chunks. Knows its exact length so the plotter can size its fold
/// without a first pass.
pub struct Samples<'a> {
    segs: std::vec::IntoIter<&'a [(u64, f64)]>,
    cur: &'a [(u64, f64)],
    remaining: usize,
}

impl<'a> Iterator for Samples<'a> {
    type Item = &'a (u64, f64);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((p, rest)) = self.cur.split_first() {
                self.cur = rest;
                self.remaining -= 1;
                return Some(p);
            }
            self.cur = self.segs.next()?;
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for Samples<'_> {}

/// Full-update recent ring size per signal (bounded and independent of the
/// whole-run memory budget). The newest samples feed live exact windows when
/// there is no log file to re-read; older history stays on the sampled path.
pub(crate) const RECENT_POINTS_PER_SIGNAL: usize = 8_192;

#[derive(Clone, Copy)]
pub(crate) struct EnvelopeBucket {
    slot: u64,
    gap_us: u64,
    min: (u64, f64),
    max: (u64, f64),
}

pub struct Subscription {
    pub latest: f64,
    /// The raw integer the latest frame carried for this signal, before
    /// factor and offset -- the Data window's Raw Value column.
    pub last_raw: i64,
    pub unit: String,
    /// The database's enum label for the latest value, if one names it.
    pub label: Option<String>,
    /// How the database types this signal (`u8`/`i16`/`f32`/`f64`); the value
    /// prints in its own format and the tag goes after it. Identity like
    /// `unit`: set from the database at subscribe time, refreshed per frame.
    pub type_tag: String,
    pub min: f64,
    pub max: f64,
    pub(crate) n: u64,
    pub last_update_us: u64,
    pub last_sample_us: u64,
    /// Consecutive value changes since the signal was last stable for a full
    /// sampling stride. A one-off step (button, mode change) is recorded
    /// immediately; a continuous 100 Hz waveform then obeys the stride so a
    /// long measurement does not fill the history with every frame.
    pub(crate) consecutive_changes: u32,
    /// Time of the last seen value change, whether or not it became a sample.
    pub(crate) last_change_us: u64,
    pub history: SampleCache,
    /// Per-stride-bucket min/max envelope built from every incoming sample,
    /// including values the sparse `history` stride rejected. Drives the
    /// lightweight overview curve when an exact window is unavailable.
    pub(crate) envelope: SampleCache,
    /// Recent full-update ring (up to `RECENT_POINTS_PER_SIGNAL` finite
    /// samples) for exact windows on unrecorded live input.
    pub(crate) recent: SampleCache,
    pub(crate) recent_seen: u64,
    pub(crate) recent_evicted: bool,
    pub(crate) envelope_bucket: Option<EnvelopeBucket>,
    /// Published views of the caches, shared with the UI by Arc and rebuilt
    /// only when sampling actually changed one of them.
    pub(crate) published: Arc<SampleCache>,
    pub(crate) published_envelope: Arc<SampleCache>,
    pub(crate) published_recent: Arc<SampleCache>,
    pub(crate) history_dirty: bool,
}

impl Subscription {
    /// Records one sample. The cache is kept until the whole-measurement
    /// memory budget says otherwise; `BusCore` trims the oldest points then,
    /// so a long run is not cut at a fixed hour or point count.
    pub(crate) fn push_sample(&mut self, t_us: u64, v: f64, min_gap: u64) {
        if v.is_finite() {
            self.recent_seen = self.recent_seen.saturating_add(1);
            self.recent.push_single(t_us, v, 1);
            self.recent.trim_to(RECENT_POINTS_PER_SIGNAL);
            self.recent_evicted =
                self.recent_evicted || self.recent_seen as usize > self.recent.len();
            self.record_envelope(t_us, v, min_gap);
            self.history_dirty = true;
        }
        // A one-off value change is real bus data even when it lands inside
        // the downsampling stride; keeping only the periodic frame makes a
        // Button-triggered message disappear. But a signal that changes on
        // every 100 Hz frame is continuous: recording each change would fill
        // an hour of history in twelve minutes. Record the first two changes
        // of a run (a pulse has two edges), then let the stride take over
        // until the value has been stable for a full stride again.
        let changed = self
            .history
            .last_value()
            .is_none_or(|previous| (previous - v).abs() > f64::EPSILON);
        if changed {
            self.consecutive_changes = self.consecutive_changes.saturating_add(1);
            self.last_change_us = t_us;
        } else if t_us.saturating_sub(self.last_change_us) >= min_gap.max(500_000) {
            // Half a second of a constant value is a real settle, not the
            // flat top of a fast waveform. Resetting on a 100 Hz sine's
            // peak would inject two extra points every cycle and push the
            // oldest part of a one-hour chart out of the display buffer.
            self.consecutive_changes = 0;
        }
        let immediate = changed && self.consecutive_changes <= 2;
        // A 100 Hz log jitters around its 10 ms period; a strict gap would
        // reject a 9 ms frame and halve the curve. Keep 80% of the stride as
        // the bin boundary so jittered frames still land, at the cost of at
        // most ~25% more points for a much faster source.
        let gap = if immediate {
            min_gap.min(1_000)
        } else {
            min_gap.saturating_sub(min_gap / 5).max(1)
        };
        if !self.history.push_single(t_us, v, gap) {
            return;
        }
        self.last_sample_us = t_us;
        self.observe(v);
        self.history_dirty = true;
    }

    fn record_envelope(&mut self, t_us: u64, value: f64, min_gap: u64) {
        let gap = min_gap.max(1);
        let slot = t_us / gap;
        if let Some(bucket) = self.envelope_bucket.as_mut()
            && bucket.slot == slot
            && bucket.gap_us == gap
        {
            if value < bucket.min.1 {
                bucket.min = (t_us, value);
            }
            if value > bucket.max.1 {
                bucket.max = (t_us, value);
            }
            return;
        }
        if let Some(bucket) = self.envelope_bucket.take() {
            self.flush_envelope(bucket);
        }
        self.envelope_bucket = Some(EnvelopeBucket {
            slot,
            gap_us: gap,
            min: (t_us, value),
            max: (t_us, value),
        });
    }

    fn flush_envelope(&mut self, bucket: EnvelopeBucket) {
        let mut points = [bucket.min, bucket.max];
        points.sort_by_key(|(at, _)| *at);
        for (at, value) in points {
            self.envelope.push_single(at, value, 1);
        }
    }

    /// Folds one sampled value into the running statistics.
    pub(crate) fn observe(&mut self, v: f64) {
        if v < self.min {
            self.min = v;
        }
        if v > self.max {
            self.max = v;
        }
        self.n += 1;
    }

    /// Forgets everything the sampler accumulates, keeping the signal's identity
    /// (`unit`, `type_tag`, `color`). Emptying the cache alone is not a reset: the sampler
    /// gates on `t_us >= last_sample_us + SAMPLE_INTERVAL_US`, so a baseline
    /// inherited from the previous run silently rejects every frame until the
    /// playhead climbs past where the old run ended -- which reads as the start
    /// of the trace going missing.
    pub(crate) fn reset_measurement(&mut self) {
        self.history.clear();
        self.envelope.clear();
        self.recent.clear();
        self.recent_seen = 0;
        self.recent_evicted = false;
        self.envelope_bucket = None;
        self.clear_accumulators();
        self.history_dirty = true;
    }

    /// Rebuilds the published Arc when the working cache changed; a
    /// pointer clone otherwise. Called once per step (and after a run
    /// reset), never per frame.
    pub(crate) fn refresh_published_history(&mut self) {
        if self.history_dirty {
            self.published = Arc::new(self.history.clone());
            self.published_envelope = Arc::new(self.envelope.clone());
            self.published_recent = Arc::new(self.recent.clone());
            self.history_dirty = false;
        }
    }

    pub(crate) fn clear_accumulators(&mut self) {
        self.latest = 0.0;
        self.last_raw = 0;
        self.label = None;
        self.min = f64::INFINITY;
        self.max = f64::NEG_INFINITY;
        self.n = 0;
        self.last_update_us = 0;
        self.last_sample_us = 0;
    }
}

/// One subscribed signal and the bus identity it is keyed by.
///
/// The two buses are different kinds of thing, so the key says so: a CAN
/// signal is named by its arbitration id and frame class (a standard and an
/// extended message sharing one number stay apart), a FlexRay signal by the
/// bus and the schedule slot carrying it. FlexRay used to be folded into the
/// CAN tuple behind a reserved id bit, which left A/B, the cycle and a second
/// cluster unexpressible and made every consumer guess which bus it was on --
/// including the CAN channel add/remove path, which rewrote that shared field
/// and so moved FlexRay keys that were never on a CAN channel at all.
/// Identity is the cluster id plus the element's own address and name. The bus
/// index is not identity: it is a routing detail the core resolves from the
/// cluster, so removing one CAN channel no longer renumbers the keys of the
/// channels that stay.
#[derive(Clone, Debug)]
pub enum SigKey {
    Can {
        cluster: ClusterId,
        id: u32,
        ext: bool,
        name: String,
    },
    Fr {
        cluster: ClusterId,
        slot: u16,
        name: String,
    },
    /// A signal decoded from one ARXML Ethernet frame on an Ethernet bus.
    Eth {
        cluster: ClusterId,
        frame: String,
        name: String,
    },
    /// A channel computed by the core from an expression over other signals.
    /// `id` is the stable definition id; `name` is what every consumer shows.
    Derived { id: String, name: String },
}

#[derive(PartialEq, Eq, Hash, PartialOrd, Ord)]
enum SigOrd<'a> {
    Can(u32, u32, bool, &'a str),
    Fr(u32, u16, &'a str),
    Eth(u32, &'a str, &'a str),
    Derived(&'a str, &'a str),
}

impl SigKey {
    fn order_key(&self) -> SigOrd<'_> {
        match self {
            Self::Can {
                cluster,
                id,
                ext,
                name,
            } => SigOrd::Can(cluster.0, *id, *ext, name),
            Self::Fr {
                cluster,
                slot,
                name,
            } => SigOrd::Fr(cluster.0, *slot, name),
            Self::Eth {
                cluster,
                frame,
                name,
            } => SigOrd::Eth(cluster.0, frame, name),
            Self::Derived { id, name } => SigOrd::Derived(id, name),
        }
    }

    pub fn can_in(cluster: ClusterId, id: u32, ext: bool, name: impl Into<String>) -> Self {
        Self::Can {
            cluster,
            id,
            ext,
            name: name.into(),
        }
    }

    pub fn fr_in(cluster: ClusterId, slot: u16, name: impl Into<String>) -> Self {
        Self::Fr {
            cluster,
            slot,
            name: name.into(),
        }
    }

    pub fn eth_in(cluster: ClusterId, frame: impl Into<String>, name: impl Into<String>) -> Self {
        Self::Eth {
            cluster,
            frame: frame.into(),
            name: name.into(),
        }
    }

    /// Cluster identity, or `None` for a derived channel.
    pub fn cluster(&self) -> Option<ClusterId> {
        match self {
            Self::Can { cluster, .. } | Self::Fr { cluster, .. } | Self::Eth { cluster, .. } => {
                Some(*cluster)
            }
            Self::Derived { .. } => None,
        }
    }

    pub fn derived(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self::Derived {
            id: id.into(),
            name: name.into(),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Can { name, .. }
            | Self::Fr { name, .. }
            | Self::Eth { name, .. }
            | Self::Derived { name, .. } => name,
        }
    }

    /// The text form used by CSV headers, derived sources and references: the
    /// canonical `sig:` spelling carrying the cluster, never a bus index.
    pub fn text(&self) -> String {
        match self {
            Self::Can {
                cluster,
                id,
                ext,
                name,
            } => format!("sig:can:{}:{id}:{ext}:{name}", cluster.0),
            Self::Fr {
                cluster,
                slot,
                name,
            } => format!("sig:fr:{}:{slot}:{name}", cluster.0),
            Self::Eth {
                cluster,
                frame,
                name,
            } => format!("sig:eth:{}:{frame}:{name}", cluster.0),
            Self::Derived { id, .. } => format!("derived:{id}"),
        }
    }

    /// Parses [`Self::text`]. A derived key carries only its id here; callers
    /// that need the display name resolve it from the definition list.
    pub fn from_text(text: &str) -> Option<Self> {
        if let Some(rest) = text.strip_prefix("derived:") {
            return (!rest.is_empty()).then(|| Self::derived(rest, ""));
        }
        let rest = text.strip_prefix("sig:")?;
        let mut parts = rest.splitn(5, ':');
        let kind = parts.next()?;
        let cluster = ClusterId(parts.next()?.parse().ok()?);
        match kind {
            "can" => {
                let id = parts.next()?.parse().ok()?;
                let ext = parts.next()? == "true";
                Some(Self::can_in(cluster, id, ext, parts.next()?))
            }
            "fr" => {
                let slot = parts.next()?.parse().ok()?;
                Some(Self::fr_in(cluster, slot, parts.next()?))
            }
            "eth" => {
                let frame = parts.next()?;
                Some(Self::eth_in(cluster, frame, parts.next()?))
            }
            _ => None,
        }
    }
}

impl PartialEq for SigKey {
    fn eq(&self, other: &Self) -> bool {
        self.order_key() == other.order_key()
    }
}

impl Eq for SigKey {}

impl std::hash::Hash for SigKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.order_key().hash(state);
    }
}

impl PartialOrd for SigKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SigKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.order_key().cmp(&other.order_key())
    }
}

pub struct GfxSignal {
    pub key: SigKey,
    pub visible: bool,
    /// This signal's value-axis policy. Each curve scales on its own: one
    /// signal riding Auto breathes with its window while a neighbour stays
    /// locked, and in one-plot-per-signal mode every pane follows its own
    /// signal's choice. In overlay the shared axis is the union of what the
    /// signals' policies ask for.
    pub y_mode: YMode,
}

/// How a Graphics window scales its value axis.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum YMode {
    /// Fit whatever the visible time window holds, every frame.
    #[default]
    Auto,
    /// Freeze the axis at the range it shows when the mode is picked. New
    /// data cannot move it until the mode is left and re-entered.
    Lock,
    /// Grow the range to contain every value the run has produced and never
    /// shrink it back, so once a value has arrived it stays on the plot.
    FitAll,
    /// Scale against the database's declared min..max per signal; a signal
    /// without declarations falls back to its observed extremes.
    Dbc,
}

impl YMode {
    pub const ALL: [YMode; 4] = [YMode::Auto, YMode::Lock, YMode::FitAll, YMode::Dbc];

    /// Project-file code; unknown values load as [`YMode::Auto`].
    pub fn to_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Self {
        Self::ALL.get(v as usize).copied().unwrap_or(YMode::Auto)
    }
}

pub struct GraphicsWindow {
    /// Stable instance id; survives saves and slot assignments.
    pub id: u32,
    pub name: String,
    pub signals: Vec<GfxSignal>,
    pub time_window_s: f64,
    pub stacked: bool,
    pub opened: bool,
    #[cfg(test)]
    pub t_offset_s: f64,
    pub show_cursor: bool,
    pub zoom_enabled: bool,
    /// Draw a dot on each sample when the visible points are sparse enough to
    /// read individually.
    pub show_markers: bool,
    /// Frozen ranges while a signal's [`YMode::Lock`] is active, keyed by the
    /// signal key's debug text. Session state only -- leaving the mode clears
    /// the entry.
    #[cfg(test)]
    pub(crate) y_locks: HashMap<String, (f64, f64)>,
    /// Legend readouts ("EngineSpeed = 100 rpm") as of the last throttled
    /// text refresh, aligned with `legend_keys`; the plot draws these so the
    /// digits hold still while the curve itself animates at full frame rate.
    /// Session state only.
    #[cfg(test)]
    pub(crate) legend_keys: Vec<SigKey>,
    #[cfg(test)]
    pub(crate) legend: Vec<String>,
}

/// How a Values row is laid out inside its window. Tiles are the old Monitor
/// cards; rows are the old Data cards.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ValueLayout {
    #[default]
    Tile,
    Row,
}

impl ValueLayout {
    pub fn to_u8(self) -> u8 {
        match self {
            Self::Tile => 0,
            Self::Row => 1,
        }
    }
}

/// Optional bar under a Values row. `Bands` needs a BandSet; `Range` uses the
/// signal's declared min..max and falls back to the observed extremes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ValueBar {
    #[default]
    None,
    Range,
    Bands,
}

impl ValueBar {
    pub fn to_u8(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Range => 1,
            Self::Bands => 2,
        }
    }

    pub fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Range,
            2 => Self::Bands,
            _ => Self::None,
        }
    }
}

/// One watched value row. The old Data row contributed the raw/min/avg/max
/// fields (rendered from the subscription), the old Monitor row contributed
/// the label/digits/bands. Both now share one row and one subscription.
pub struct ValueRow {
    pub key: SigKey,
    pub label: String,
    pub digits: usize,
    pub bands: Vec<crate::band::Band>,
    pub band_set_id: Option<String>,
    pub layout: ValueLayout,
    pub bar: ValueBar,
}

impl Default for ValueRow {
    fn default() -> Self {
        Self {
            key: SigKey::can_in(crate::model::ClusterId(0), 0, false, String::new()),
            label: String::new(),
            digits: 1,
            bands: vec![crate::band::Band::final_band(Some(0))],
            band_set_id: None,
            layout: ValueLayout::Row,
            bar: ValueBar::None,
        }
    }
}

pub struct ValuesWindow {
    /// Stable instance id; survives saves and slot assignments.
    pub id: u32,
    pub name: String,
    pub rows: Vec<ValueRow>,
    pub columns: u8,
    pub opened: bool,
    /// Value/unit/raw strings as of the last throttled text refresh; the
    /// table draws these so digits hold still long enough to read, while
    /// the bar next to them animates at full frame rate.
    #[cfg(test)]
    pub(crate) text_keys: Vec<SigKey>,
    #[cfg(test)]
    pub(crate) text_cache: Vec<[String; 5]>,
}

/// A signal's custom state definitions -- CANoe's "Value Definition"
/// rows. Ascending cut points split the value axis into bands; band i
/// holds `cuts[i-1] <= v < cuts[i]` (the first from -inf, the last to
/// +inf, and a cut value itself belongs to the band above it). Every
/// band carries its own name and fill color; `None` means automatic --
/// the band takes a stable palette slot like auto-colored values do.
#[derive(Clone)]
pub struct StateRule {
    pub bands: Vec<crate::band::Band>,
    pub band_set_id: Option<String>,
}

impl StateRule {
    /// The band index holding `v`.
    pub fn band(&self, v: f64) -> usize {
        crate::band::band_index(&self.bands, v).unwrap_or(self.bands.len())
    }

    pub fn label(&self, index: usize) -> String {
        self.bands
            .get(index)
            .map(|band| band.text.clone())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| format!("band {index}"))
    }

    pub fn color(&self, index: usize) -> usize {
        self.bands
            .get(index)
            .and_then(|band| band.color)
            .map(usize::from)
            .unwrap_or(index % 8)
    }
}

/// The State Tracker window: signals rendered as constant-value state
/// bands over a live trailing window, CANoe-style. An observer like
/// Graphics/Data: rows share their signal model so the selection popup,
/// the shared list, and persistence treat all three alike (the value-axis
/// policy is dead weight here but harmless).
pub struct StateWin {
    /// Stable instance id; survives saves and slot assignments.
    pub id: u32,
    pub name: String,
    pub opened: bool,
    pub signals: Vec<GfxSignal>,
    /// Width of the live trailing window in seconds. The tracker always
    /// rides the live edge; panning belongs to the curve windows.
    pub time_window_s: f64,
    /// Session memory of one palette slot per state value, keyed by signal
    /// then by the value's bits: a value keeps the slot it first drew
    /// with, so the same value keeps the same color as the run goes on
    /// and new states never reshuffle the old ones. Not persisted.
    pub(crate) color_slots: HashMap<SigKey, HashMap<u64, usize>>,
    /// Custom state bands per signal key (CANoe's Value Definition). When
    /// present, the signal is in custom mode and the rule drives both the
    /// band labels and the fill colors. Absent means default mode: states
    /// come from the VAL_ table or observed values.
    pub rules: HashMap<SigKey, StateRule>,
    /// Default-mode color overrides per signal key, keyed by the state
    /// value's normalized bits: an entry pins one state's color while the
    /// rest stay automatic.
    pub overrides: HashMap<SigKey, HashMap<u64, [f32; 3]>>,
    /// Minimum display duration in milliseconds: state bands shorter than
    /// this are absorbed into the band before them (the first into the
    /// one after), so a jittery signal stays readable. 0 shows everything.
    pub min_shown_ms: u64,
}

impl Default for StateWin {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            opened: false,
            signals: Vec::new(),
            time_window_s: 20.0,
            color_slots: HashMap::new(),
            rules: HashMap::new(),
            overrides: HashMap::new(),
            min_shown_ms: 0,
        }
    }
}

use std::collections::HashMap;

use crate::app::App;

impl App {
    /// The sampling stride the signal caches should hold right now: derived
    /// from the smallest open Graphics window so a tight zoom gets every
    /// signal update, while wide windows keep the coarse stride that bounds
    /// the cache to a few ten-thousand points per signal.
    pub(crate) fn wanted_stride_us(&self) -> u64 {
        if let Some(stride) = self.plot_stride_us {
            return stride.clamp(MIN_STRIDE_US, SAMPLE_INTERVAL_US);
        }
        let min_window_us = self
            .graphics
            .iter()
            .filter(|g| g.opened)
            .map(|g| (g.time_window_s * 1e6) as u64)
            .min()
            .unwrap_or(u64::MAX);
        (min_window_us / STRIDE_POINTS_PER_WINDOW).clamp(MIN_STRIDE_US, SAMPLE_INTERVAL_US)
    }

    /// The database's declared min..max for a signal -- the scale the Data
    /// window's bar draws against. None when no database names the signal
    /// or declares a usable range on it.
    pub(crate) fn declared_range(&self, key: &SigKey) -> Option<(f64, f64)> {
        // The two databases are shaped differently -- a DBC message is named by
        // its arbitration id, a FlexRay one by the slot carrying it -- so the
        // lookup dispatches on the key instead of reading one field as both.
        let (min, max) = match key {
            SigKey::Can { id, ext, name, .. } => {
                let ch = self.key_bus(key)?;
                let sig = self
                    .snap
                    .channels
                    .get(ch as usize)
                    .and_then(|c| c.dbc.as_deref())
                    .and_then(|db| db.messages.get(&(*id, *ext)))
                    .and_then(|m| m.signals.iter().find(|s| &s.name == name))?;
                (sig.min, sig.max)
            }
            SigKey::Fr { slot, name, .. } => {
                let bus = self.key_bus(key)?;
                let sig = self.fr_db(bus).and_then(|db| db.slot_signal(*slot, name))?;
                (sig.min, sig.max)
            }
            // The Ethernet matrix declares compu methods but no min..max, and
            // a derived channel has no declaration at all: both fall back to
            // their observed extremes.
            SigKey::Eth { .. } | SigKey::Derived { .. } => return None,
        };
        (max > min).then_some((min, max))
    }

    /// Refreshes Values window `i`'s throttled text fixture used by the text
    /// sync tests.
    #[cfg(test)]
    pub(crate) fn sync_values_text(&mut self, i: usize) {
        let keys: Vec<SigKey> = self.values_windows[i]
            .rows
            .iter()
            .map(|s| s.key.clone())
            .collect();
        if self.values_windows[i].text_keys == keys && !self.text_fresh {
            return;
        }
        let mut rows = Vec::with_capacity(keys.len());
        for key in &keys {
            let Some(sub) = self.sub_view(key) else {
                continue;
            };
            rows.push([
                sub.label
                    .clone()
                    .unwrap_or_else(|| crate::dbc::fmt_decoded(&sub.type_tag, sub.latest)),
                sub.unit.clone(),
                sub.last_raw.to_string(),
                crate::dbc::fmt_decoded(&sub.type_tag, sub.min),
                crate::dbc::fmt_decoded(&sub.type_tag, sub.max),
            ]);
        }
        let win = &mut self.values_windows[i];
        win.text_keys = keys;
        win.text_cache = rows;
    }

    /// Refreshes Graphics window `i`'s throttled legend snapshot -- the
    /// "{name} = {value}" readouts the plot draws over the curves. Same gate
    /// as [`App::sync_data_text`]: no-op unless the text gate says so or the
    /// visible signal set changed.
    #[cfg(test)]
    pub(crate) fn sync_gfx_legend(&mut self, i: usize) {
        let keys: Vec<SigKey> = self.graphics[i]
            .signals
            .iter()
            .filter(|s| s.visible)
            .map(|s| s.key.clone())
            .collect();
        if self.graphics[i].legend_keys == keys && !self.text_fresh {
            return;
        }
        let legend = keys
            .iter()
            .map(|key| match self.sub_view(key) {
                Some(sub) => {
                    format!(
                        "{} = {}",
                        key.name(),
                        crate::dbc::fmt_signal_value(
                            sub.latest,
                            &sub.unit,
                            &sub.type_tag,
                            sub.label.as_deref(),
                        )
                    )
                }
                None => format!("{} = -", key.name()),
            })
            .collect();
        let win = &mut self.graphics[i];
        win.legend_keys = keys;
        win.legend = legend;
    }

    /// Starts caching one signal on the bus (command `Subscribe`; the
    /// creation semantics live there now).
    pub fn subscribe(&mut self, key: SigKey) {
        self.send(crate::bus::BusCommand::Subscribe { key });
    }

    /// This frame's snapshot view of subscribed signal `key`. All UI
    /// reads of subscription state go through here, never the live map.
    pub(crate) fn sub_view(&self, key: &SigKey) -> Option<&crate::bus::SubView> {
        self.snap.subs.iter().find(|s| &s.key == key)
    }

    /// Drops the subscription if no Graphics/Values window or State Tracker
    /// row references the signal anymore. The "still referenced" judgement
    /// is UI policy; the removal itself goes through the command so
    /// the bus owns its own map.
    pub fn prune_signal(&mut self, key: &SigKey) {
        // A derived lane's subscription is owned by its definition; the
        // definition command removes it, never an observer row going away.
        if matches!(key, SigKey::Derived { .. }) {
            return;
        }
        let in_use = self
            .graphics
            .iter()
            .any(|g| g.signals.iter().any(|s| &s.key == key))
            || self
                .values_windows
                .iter()
                .any(|w| w.rows.iter().any(|r| &r.key == key))
            || self
                .state_trackers
                .iter()
                .any(|w| w.signals.iter().any(|s| &s.key == key));
        if !in_use {
            self.send(crate::bus::BusCommand::Unsubscribe { key: key.clone() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SampleCache;

    /// The allocation-free single-point path must accept and place points
    /// exactly like the generic one-point `merge` call it replaced.
    #[test]
    fn push_single_matches_the_one_point_merge_path() {
        let points = [
            (0u64, 1.0f64),
            (100, 2.0),
            (120, 3.0),
            (500, 4.0),
            (90, 5.0),
            (499, 6.0),
            (1_000, 7.0),
            (1_000, 8.0),
            (1_050, 9.0),
            (1_200, 10.0),
        ];
        for gap in [0u64, 1, 50, 250] {
            let mut single = SampleCache::default();
            let mut merged = SampleCache::default();
            for &(t, v) in &points {
                let took_single = single.push_single(t, v, gap);
                let took_merged = !merged.merge(&[(t, v)], gap).is_empty();
                assert_eq!(took_single, took_merged, "gap {gap}, point {t}");
                assert_eq!(
                    single.iter().copied().collect::<Vec<_>>(),
                    merged.iter().copied().collect::<Vec<_>>(),
                    "gap {gap}, point {t}"
                );
            }
        }
    }
}
