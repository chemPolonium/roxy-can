//! The trace ring: the run's last `TRACE_LIMIT` frames. Storage is
//! chunked so that publishing a snapshot shares sealed chunks instead of
//! copying the whole ring -- the same discipline as the signal-history
//! cache: append into a live tail, seal it by move when it outgrows
//! [`SEAL_FRAMES`], mutate shared chunks only through `Arc::make_mut`,
//! and publish by refcount bumps plus one tail copy.
//!
//! Frames the limit trims are **not** lost: they stay in a bounded memory
//! archive that the trace export replays ahead of the hot ring, so a long
//! capture keeps its head without writing a temporary file to disk.

use crate::can::frame::CanFrame;
use std::sync::Arc;

/// One FlexRay frame as the Trace window shows it: the static/dynamic
/// slot address, the cycle it arrived in and the raw payload. FR rows
/// live in their own ring and never enter the CAN aggregates, load
/// rollups or signal subscriptions -- a watch-only diagnostic.
#[derive(Clone, Debug, PartialEq)]
pub struct FrRow {
    /// Which FlexRay bus this row arrived on -- the cluster index, not a CAN
    /// channel. The live watch stamps its own index, which is what lets
    /// several ports be watched at once; a BLF carries the same number per
    /// object (`wClusterNo`, and real recordings do hold two clusters), while
    /// an ASC has no such field and reads back as bus 0.
    pub bus: u8,
    pub t_us: u64,
    /// The reception channel: 0 = A, 1 = B. 2 = unknown -- the event
    /// buffer's channel-mask offset is not probe-verified yet.
    pub ab: u8,
    pub slot: u16,
    pub cycle: u8,
    pub payload: Vec<u8>,
    pub header_crc: u16,
    pub flags: u16,
    /// The frame name the log carried, when the format names frames
    /// (CANoe ASC does). The description database, when one is loaded,
    /// takes precedence in the display.
    pub name: Option<String>,
}

/// The FlexRay trace ring: the run's last rows, oldest first. Chunked and
/// `Arc`-shared like the CAN ring: a FlexRay-only log ingests a row roughly
/// every millisecond, and each of those laps republishes, so a whole-ring copy
/// here would cost the ring's size per lap (measured 8 ms at 39k rows, 47 ms
/// at the 200k cap -- enough to pin the core thread and stop it answering
/// commands). Sealing bounds one publish to the live tail plus chunk
/// refcounts.
#[derive(Debug, Default)]
pub struct FrRing {
    chunks: Vec<Arc<Vec<FrRow>>>,
    tail: Vec<FrRow>,
    total: usize,
    /// Rows trimmed from the head since the last `clear`.
    dropped: u64,
}

impl FrRing {
    /// Appends a row and trims the head past `limit`.
    pub fn push(&mut self, row: FrRow, limit: usize) {
        self.tail.push(row);
        self.total += 1;
        if self.tail.len() >= SEAL_FRAMES {
            let sealed = Arc::new(std::mem::take(&mut self.tail));
            self.chunks.push(sealed);
            self.tail.reserve(SEAL_FRAMES);
        }
        self.enforce_limit(limit.max(1));
    }

    /// Drops the oldest rows until at most `limit` remain: whole stale chunks
    /// first, then the head chunk trimmed in place (COW, so a published view
    /// keeps reading the chunk it holds).
    fn enforce_limit(&mut self, limit: usize) {
        let mut overflow = self.total.saturating_sub(limit);
        while overflow > 0 {
            let Some(head_len) = self.chunks.first().map(|c| c.len()) else {
                let stale = overflow.min(self.tail.len());
                self.tail.drain(..stale);
                self.total -= stale;
                self.dropped += stale as u64;
                return;
            };
            if head_len <= overflow {
                let gone = self.chunks.remove(0);
                self.total -= gone.len();
                self.dropped += gone.len() as u64;
                overflow -= gone.len();
            } else {
                let head = Arc::make_mut(self.chunks.first_mut().expect("checked above"));
                head.drain(..overflow);
                self.total -= overflow;
                self.dropped += overflow as u64;
                overflow = 0;
            }
        }
    }

    /// Rows trimmed from the head since the last clear.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Drops every row of one cluster -- the FlexRay bus-removal path, twin of
    /// [`TraceRing::rewrite`] minus the renumbering (a cluster index is not a
    /// list position, so the other clusters stay where they are). The rows are
    /// not counted as `dropped`: that counter means "trimmed for space", and
    /// traffic the operator deleted on purpose is a different fact.
    pub fn drop_bus(&mut self, bus: u8) {
        let mut gone = 0usize;
        for c in &mut self.chunks {
            let c = Arc::make_mut(c);
            let before = c.len();
            c.retain(|row| row.bus != bus);
            gone += before - c.len();
        }
        let before = self.tail.len();
        self.tail.retain(|row| row.bus != bus);
        gone += before - self.tail.len();
        self.total -= gone;
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.tail.clear();
        self.total = 0;
        self.dropped = 0;
    }

    /// The snapshot's view: chunk refcounts plus one tail copy.
    pub fn publish(&self) -> Arc<FrTraceView> {
        Arc::new(FrTraceView {
            chunks: self.chunks.clone(),
            tail: self.tail.clone(),
            total: self.total,
            dropped: self.dropped(),
        })
    }

    /// Core-side iteration, for test assertions on the working ring.
    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = &FrRow> {
        self.chunks
            .iter()
            .flat_map(|c| c.iter())
            .chain(self.tail.iter())
    }
}

/// The published view of an [`FrRing`]: sealed chunks shared by `Arc`, only
/// the live tail copied. Indexable and double-ended because the Trace window
/// merges FlexRay rows into the CAN table newest-first.
#[derive(Debug, Default)]
pub struct FrTraceView {
    chunks: Vec<Arc<Vec<FrRow>>>,
    tail: Vec<FrRow>,
    total: usize,
    dropped: u64,
}

impl FrTraceView {
    pub fn len(&self) -> usize {
        self.total
    }

    /// Rows trimmed from the head since the last clear. `len` alone stops
    /// changing once the ring is full, so the web store needs this to notice
    /// that new rows arrived.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    pub fn get(&self, i: usize) -> Option<&FrRow> {
        let mut off = i;
        for c in &self.chunks {
            if off < c.len() {
                return c.get(off);
            }
            off -= c.len();
        }
        self.tail.get(off)
    }

    /// The newest row, the way [`TraceView::last`] gives the newest frame.
    #[cfg(test)]
    pub fn last(&self) -> Option<&FrRow> {
        self.get(self.total.saturating_sub(1))
    }

    pub fn iter(&self) -> FrTraceIter<'_> {
        let mut front_segs: Vec<&[FrRow]> = Vec::with_capacity(self.chunks.len() + 1);
        let mut back_segs: Vec<&[FrRow]> = Vec::with_capacity(self.chunks.len() + 1);
        for c in &self.chunks {
            front_segs.push(c);
            back_segs.push(c);
        }
        front_segs.push(&self.tail);
        back_segs.push(&self.tail);
        back_segs.reverse();
        FrTraceIter {
            front_segs: front_segs.into_iter(),
            front_cur: &[],
            back_segs: back_segs.into_iter(),
            back_cur: &[],
            remaining: self.total,
        }
    }
}

impl std::ops::Index<usize> for FrTraceView {
    type Output = FrRow;

    fn index(&self, i: usize) -> &Self::Output {
        self.get(i)
            .unwrap_or_else(|| panic!("FR trace view index {i} out of bounds"))
    }
}

/// Double-ended iteration over an [`FrTraceView`]. Front and back cursors walk
/// their own copies of the segment list; the shared count is what keeps a
/// mixed-direction walk yielding every row exactly once.
pub struct FrTraceIter<'a> {
    front_segs: std::vec::IntoIter<&'a [FrRow]>,
    front_cur: &'a [FrRow],
    back_segs: std::vec::IntoIter<&'a [FrRow]>,
    back_cur: &'a [FrRow],
    remaining: usize,
}

impl<'a> Iterator for FrTraceIter<'a> {
    type Item = &'a FrRow;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some((r, rest)) = self.front_cur.split_first() {
                self.front_cur = rest;
                self.remaining -= 1;
                return Some(r);
            }
            self.front_cur = self.front_segs.next()?;
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for FrTraceIter<'_> {}

impl<'a> DoubleEndedIterator for FrTraceIter<'a> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some((r, rest)) = self.back_cur.split_last() {
                self.back_cur = rest;
                self.remaining -= 1;
                return Some(r);
            }
            self.back_cur = self.back_segs.next()?;
        }
    }
}

/// Frames accumulate in the live tail and are sealed into an immutable
/// shared chunk at this size, bounding a publish's copy to one tail.
const SEAL_FRAMES: usize = 512;

/// Trimmed frames stay in RAM for export. The cap bounds the memory a long
/// run may pin; past it the oldest archived frames are forgotten (the live
/// ring is untouched). No temporary file is opened, so a replay never writes
/// to disk just because Trace overflowed.
const ARCHIVE_FRAMES: usize = 1_000_000;

/// The bus-side ring: append at the back, trim from the front once the
/// limit is exceeded -- and everything trimmed lands in the memory
/// archive instead of vanishing. Head trims are accounted either way:
/// the dropped count and the first trimmed frame's timestamp stay
/// queryable. The limit is soft by at most one trim batch so a full ring
/// trims chunks in bulk instead of one frame per arrival.
#[derive(Debug, Default)]
pub struct TraceRing {
    chunks: Vec<Arc<Vec<CanFrame>>>,
    tail: Vec<CanFrame>,
    total: usize,
    /// Frames trimmed from the head since the last `clear`.
    dropped: u64,
    /// Timestamp of the first frame the ring ever dropped (its own
    /// timeline), so the loss has a visible position, not just a count.
    first_dropped_t_us: Option<u64>,
    /// Trimmed frames, oldest first, bounded by [`ARCHIVE_FRAMES`].
    archive: std::collections::VecDeque<CanFrame>,
}

impl TraceRing {
    pub fn push(&mut self, f: CanFrame) {
        self.tail.push(f);
        self.total += 1;
        if self.tail.len() >= SEAL_FRAMES {
            let sealed = Arc::new(std::mem::take(&mut self.tail));
            self.chunks.push(sealed);
            self.tail.reserve(SEAL_FRAMES);
        }
    }

    /// Drops the oldest frames until at most `limit` remain: whole stale
    /// chunks first, then the head chunk trimmed in place (COW, so a
    /// published view keeps reading the chunk it holds).
    pub fn enforce_limit(&mut self, limit: usize) {
        // Trimming one frame per arrival makes the head-chunk drain O(chunk)
        // on every arrival once the ring is full. Let the ring overshoot by
        // at most one small batch, then trim back to exactly the limit.
        let batch = (limit / 8).clamp(1, 64);
        if self.total <= limit.saturating_add(batch) {
            return;
        }
        let mut overflow = self.total.saturating_sub(limit);
        while overflow > 0 {
            let Some(head_len) = self.chunks.first().map(|c| c.len()) else {
                let stale = overflow.min(self.tail.len());
                Self::note_dropped_parts(
                    &mut self.dropped,
                    &mut self.first_dropped_t_us,
                    &mut self.archive,
                    &self.tail[..stale],
                );
                self.tail.drain(..stale);
                self.total -= stale;
                return;
            };
            if head_len <= overflow {
                let dropped = self.chunks.remove(0);
                self.note_dropped(&dropped);
                overflow -= dropped.len();
                self.total -= dropped.len();
            } else {
                let head = Arc::make_mut(self.chunks.first_mut().expect("checked above"));
                Self::note_dropped_parts(
                    &mut self.dropped,
                    &mut self.first_dropped_t_us,
                    &mut self.archive,
                    &head[..overflow],
                );
                head.drain(..overflow);
                self.total -= overflow;
                overflow = 0;
            }
        }
    }

    fn note_dropped(&mut self, frames: &[CanFrame]) {
        Self::note_dropped_parts(
            &mut self.dropped,
            &mut self.first_dropped_t_us,
            &mut self.archive,
            frames,
        );
    }

    /// Copies trimmed frames into the bounded archive without allocating a
    /// temporary `Vec` for the slice being trimmed from the ring.
    fn note_dropped_parts(
        dropped: &mut u64,
        first_dropped_t_us: &mut Option<u64>,
        archive: &mut std::collections::VecDeque<CanFrame>,
        frames: &[CanFrame],
    ) {
        if frames.is_empty() {
            return;
        }
        *dropped += frames.len() as u64;
        if first_dropped_t_us.is_none() {
            *first_dropped_t_us = Some(frames[0].t_us);
        }
        archive.extend(frames.iter().copied());
        if archive.len() > ARCHIVE_FRAMES {
            archive.drain(..archive.len() - ARCHIVE_FRAMES);
        }
    }

    /// Rewrites every frame in place and drops the frames the rewrite
    /// rejects -- the bus-removal path (filter out one channel, shift the
    /// others down). One COW per touched chunk.
    pub fn rewrite(&mut self, mut f: impl FnMut(&mut CanFrame) -> bool) {
        let mut dropped = 0usize;
        for c in &mut self.chunks {
            let c = Arc::make_mut(c);
            let before = c.len();
            c.retain_mut(|frame| f(frame));
            dropped += before - c.len();
        }
        let before = self.tail.len();
        self.tail.retain_mut(|frame| f(frame));
        dropped += before - self.tail.len();
        self.total -= dropped;
    }

    /// The snapshot's view: chunk refcounts plus one tail copy.
    pub fn publish(&self) -> Arc<TraceView> {
        Arc::new(TraceView {
            chunks: self.chunks.clone(),
            tail: self.tail.clone(),
            total: self.total,
            dropped: self.dropped,
            first_dropped_t_us: self.first_dropped_t_us,
        })
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.total
    }

    /// The newest frame, wherever it lives.
    #[cfg(test)]
    pub fn back(&self) -> Option<&CanFrame> {
        self.tail
            .last()
            .or_else(|| self.chunks.last().and_then(|c| c.last()))
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.tail.clear();
        self.total = 0;
        self.dropped = 0;
        self.first_dropped_t_us = None;
        self.archive.clear();
    }

    /// Frames trimmed from the head since the last clear, and where the
    /// loss began (the first dropped frame's own timestamp).
    #[cfg(test)]
    pub fn head_loss(&self) -> (u64, Option<u64>) {
        (self.dropped, self.first_dropped_t_us)
    }

    /// The memory archive, oldest first, up to the `dropped_then` a published
    /// view saw. The snapshot can lag the core by one lap; that view still
    /// shows the frames trimmed since, so only strictly older archive frames
    /// belong ahead of it. `u64::MAX` asks for everything retained.
    pub fn archive_frames(&self, dropped_then: u64) -> Vec<CanFrame> {
        let oldest = self.dropped - self.archive.len() as u64;
        let keep = dropped_then.min(self.dropped).saturating_sub(oldest) as usize;
        self.archive.iter().take(keep).copied().collect()
    }

    /// Core-side iteration, for test assertions on the working ring.
    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = &CanFrame> {
        self.chunks
            .iter()
            .flat_map(|c| c.iter())
            .chain(self.tail.iter())
    }
}

/// The frontend's frozen view of the ring at a publish instant.
#[derive(Debug, Default)]
pub struct TraceView {
    chunks: Vec<Arc<Vec<CanFrame>>>,
    tail: Vec<CanFrame>,
    total: usize,
    dropped: u64,
    first_dropped_t_us: Option<u64>,
}

impl TraceView {
    pub fn len(&self) -> usize {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Frames the ring trimmed from its head (the loss the limit causes),
    /// and the first lost frame's timestamp when any were lost.
    pub fn head_loss(&self) -> (u64, Option<u64>) {
        (self.dropped, self.first_dropped_t_us)
    }

    #[cfg(test)]
    pub fn last(&self) -> Option<&CanFrame> {
        self.tail
            .last()
            .or_else(|| self.chunks.last().and_then(|c| c.last()))
    }

    pub fn iter(&self) -> TraceIter<'_> {
        let mut front_segs: Vec<&[CanFrame]> = Vec::with_capacity(self.chunks.len() + 1);
        let mut back_segs: Vec<&[CanFrame]> = Vec::with_capacity(self.chunks.len() + 1);
        for c in &self.chunks {
            front_segs.push(c);
            back_segs.push(c);
        }
        front_segs.push(&self.tail);
        back_segs.push(&self.tail);
        // The back cursor walks segments last-to-first and each segment
        // from its own end.
        back_segs.reverse();
        TraceIter {
            front_segs: front_segs.into_iter(),
            front_cur: &[],
            back_segs: back_segs.into_iter(),
            back_cur: &[],
            remaining: self.total,
        }
    }
}

/// Double-ended iteration over a [`TraceView`]. Front and back cursors
/// walk their own copies of the segment list; the shared `remaining`
/// count is what keeps a mixed-direction walk yielding every frame
/// exactly once.
pub struct TraceIter<'a> {
    front_segs: std::vec::IntoIter<&'a [CanFrame]>,
    front_cur: &'a [CanFrame],
    back_segs: std::vec::IntoIter<&'a [CanFrame]>,
    back_cur: &'a [CanFrame],
    remaining: usize,
}

impl<'a> Iterator for TraceIter<'a> {
    type Item = &'a CanFrame;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some((f, rest)) = self.front_cur.split_first() {
                self.front_cur = rest;
                self.remaining -= 1;
                return Some(f);
            }
            self.front_cur = self.front_segs.next()?;
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for TraceIter<'_> {}

impl<'a> DoubleEndedIterator for TraceIter<'a> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some((f, rest)) = self.back_cur.split_last() {
                self.back_cur = rest;
                self.remaining -= 1;
                return Some(f);
            }
            self.back_cur = self.back_segs.next()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::can::frame::{Direction, FrameFlags, MAX_CAN_FD_LEN};

    fn frame(t_us: u64) -> CanFrame {
        CanFrame {
            t_us,
            channel: 0,
            id: 0x100,
            extended: false,
            len: 0,
            data: [0; MAX_CAN_FD_LEN],
            dir: Direction::Rx,
            flags: FrameFlags::NONE,
        }
    }

    /// The ring's limit trims the head, and the trim is *accounted*: how
    /// many frames were lost and where the loss began.
    #[test]
    fn head_drops_are_accounted_with_their_first_timestamp() {
        let mut ring = TraceRing::default();
        for t in 0..10u64 {
            ring.push(frame(t * 100));
        }
        ring.enforce_limit(5);
        assert_eq!(ring.len(), 5);
        let (dropped, first) = ring.head_loss();
        assert_eq!((dropped, first), (5, Some(0)), "the five oldest, from t=0");

        // Losing more moves the count, not the remembered origin.
        for t in 10..15u64 {
            ring.push(frame(t * 100));
        }
        ring.enforce_limit(5);
        let (dropped, first) = ring.head_loss();
        assert_eq!((dropped, first), (10, Some(0)));

        ring.clear();
        assert_eq!(ring.head_loss(), (0, None), "a fresh run forgets the loss");
    }

    /// Trimmed frames stay in memory, in order, with payloads and flags
    /// intact. A fresh run forgets them; no temporary file is involved.
    #[test]
    fn trimmed_frames_are_archived_in_memory() {
        let mut ring = TraceRing::default();
        for t in 0..10u64 {
            let mut f = frame(t * 100);
            f.data[0] = t as u8;
            if t == 3 {
                f.flags = crate::can::frame::FrameFlags::FD;
                f.len = 12;
            }
            ring.push(f);
        }
        ring.enforce_limit(5);

        let archived = ring.archive_frames(u64::MAX);
        assert_eq!(archived.len(), 5);
        for (k, f) in archived.iter().enumerate() {
            assert_eq!(f.t_us, k as u64 * 100);
            assert_eq!(f.data[0], k as u8, "payloads round-trip");
        }
        assert_eq!(archived[3].flags, crate::can::frame::FrameFlags::FD);
        assert_eq!(archived[3].len, 12, "FD payload length survives");

        // More trims append; a clear forgets the archive for the fresh run.
        for t in 10..15u64 {
            ring.push(frame(t * 100));
        }
        ring.enforce_limit(5);
        assert_eq!(
            ring.archive_frames(u64::MAX).len(),
            10,
            "trims append in order"
        );
        // A snapshot that saw only the first trim stops at its dropped count,
        // so the export cannot repeat frames its hot ring still shows.
        let older = ring.archive_frames(5);
        assert_eq!(older.len(), 5);
        assert_eq!(older[4].t_us, 400);
        assert!(ring.archive_frames(0).is_empty());
        ring.clear();
        assert!(ring.archive_frames(u64::MAX).is_empty());
    }

    fn fr_row(slot: u16, cycle: u8) -> FrRow {
        FrRow {
            bus: 0,
            t_us: 0,
            ab: 2,
            slot,
            cycle,
            payload: vec![slot as u8; 8],
            header_crc: 0xABCD,
            flags: 0,
            name: None,
        }
    }

    /// The FR ring trims its head past the limit and accounts the loss;
    /// a clear forgets everything. Published views are frozen copies.
    #[test]
    fn the_fr_ring_trims_and_accounts() {
        let mut ring = FrRing::default();
        for slot in 1..=5u16 {
            ring.push(fr_row(slot, slot as u8), 3);
        }
        assert_eq!(ring.iter().count(), 3, "only the last three remain");
        assert_eq!(ring.dropped(), 2);
        let kept: Vec<u16> = ring.iter().map(|r| r.slot).collect();
        assert_eq!(kept, vec![3, 4, 5]);

        let view = ring.publish();
        assert_eq!(view.len(), 3);
        assert_eq!(
            view.dropped(),
            2,
            "a full ring still tells the web store that new rows arrived"
        );
        assert_eq!(view[0].slot, 3);
        assert_eq!(view[2].header_crc, 0xABCD);

        ring.clear();
        assert_eq!(ring.iter().count(), 0);
        assert_eq!(ring.dropped(), 0, "a fresh run forgets the loss");
    }

    /// Two publishes of an unchanged ring hand out the *same* sealed chunk:
    /// a publish ref-counts chunks and copies only the live tail. Deep-copying
    /// the ring instead costs its size per lap -- 8 ms at 39k FlexRay rows,
    /// 47 ms at the 200k cap -- and a FlexRay replay ingests a row about every
    /// millisecond, which pins the core thread so it stops answering commands.
    #[test]
    fn an_fr_publish_shares_its_sealed_chunks() {
        let mut ring = FrRing::default();
        for i in 0..(SEAL_FRAMES as u64 * 3) {
            ring.push(fr_row(1, i as u8), usize::MAX);
        }
        let first = ring.publish();
        assert_eq!(first.len(), SEAL_FRAMES * 3, "all three chunks are in");
        let sealed = Arc::as_ptr(first.chunks.first().expect("a sealed chunk"));

        ring.push(fr_row(2, 0), usize::MAX);
        let second = ring.publish();
        assert_eq!(
            Arc::as_ptr(second.chunks.first().expect("a sealed chunk")),
            sealed,
            "the chunk the first view already holds is shared, not recopied"
        );
        assert_eq!(second.len(), first.len() + 1);
        assert_eq!(second.iter().next_back().map(|r| r.slot), Some(2));
    }
}
