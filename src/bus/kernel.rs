//! Kernel timing: one bus timeline, one pacemaker, one deadline set.
//!
//! The replay valve (`ReplaySource`) keeps the log-side pacing rules
//! (anchor/speed/Fast/limit). This module owns the half shared with
//! simulation: how wall time maps to bus time, how a pause freezes both, and
//! which producer has the earliest pending work. Hosts ask
//! [`BusCore::next_deadline`] instead of waking on a fixed cadence, so a
//! stopped or quiet bus sleeps until something is actually due.

use super::*;

/// Wall time of one live-adapter receive drain. Only real hardware is due on
/// wall time; everything simulated is scheduled in bus time.
pub(crate) const HW_RX_POLL_US: u64 = 1_000;
/// A parked or test-double attachment still drains its queue (discarding
/// while parked) at a gentler cadence.
const HW_PARKED_POLL_US: u64 = 5_000;

/// The wall-to-bus timing state shared by simulation and replay.
///
/// Simulation maps bus time 1:1 to unpaused wall time. Replay leaves bus time
/// to the log's own timestamps and only skips wall spans spent paused. Both
/// modes share the anchor and pause bookkeeping here, so `advance_clock`,
/// `next_deadline` and every host agree on one mapping.
#[derive(Clone, Debug, Default)]
pub(crate) struct Pacemaker {
    /// Wall time of the last accepted tick, in the host's wall-clock base.
    wall_us: u64,
    /// Wall time at which the current pause began; `None` while running.
    paused_at_us: Option<u64>,
}

impl Pacemaker {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Fresh run: restart the wall anchor so the new run's bus clock starts
    /// at zero, and drop any stale pause stamp.
    pub(crate) fn reset(&mut self) {
        self.wall_us = 0;
        self.paused_at_us = None;
    }

    pub(crate) fn paused(&self) -> bool {
        self.paused_at_us.is_some()
    }

    #[cfg(test)]
    pub(crate) fn paused_at(&self) -> Option<u64> {
        self.paused_at_us
    }

    /// Marks the start of a wall pause. Repeated calls keep the first stamp;
    /// the pause's wall span is skipped on the resume tick.
    pub(crate) fn note_pause(&mut self, now_us: u64) {
        if self.paused_at_us.is_none() {
            self.paused_at_us = Some(now_us);
        }
    }

    /// Applies one wall tick. Returns the wall span spent paused (which a
    /// paced source skips with `shift_time`) and the bus-time delta
    /// simulation should add. A resume tick absorbs the pause and never
    /// advances bus time by it.
    pub(crate) fn advance(&mut self, now_us: u64, simulation: bool) -> (Option<u64>, u64) {
        if let Some(paused_at) = self.paused_at_us.take() {
            let span = now_us.saturating_sub(paused_at);
            self.wall_us = now_us;
            return (Some(span), 0);
        }
        let delta = now_us.saturating_sub(self.wall_us);
        self.wall_us = now_us;
        (None, if simulation { delta } else { 0 })
    }

    /// Projects the wall instant at which `bus_target` arrives on the bus
    /// timeline, given the bus clock's current value and wall time `now`.
    /// Accounts for wall time elapsed since the last accepted tick because
    /// the next tick's delta has not been applied yet when a host asks.
    pub(crate) fn wall_for_bus(&self, wall_now: u64, bus_now: u64, bus_target: u64) -> u64 {
        let projected_bus = bus_now.saturating_add(wall_now.saturating_sub(self.wall_us));
        wall_now.saturating_add(bus_target.saturating_sub(projected_bus))
    }
}

/// First bus instant at which a message last seen at `last_t_us` is past the
/// grace window: `missing_offender` is strictly greater than `period*grace`.
pub(crate) fn silence_deadline(last_t_us: u64, period_us: u64, grace: u64) -> u64 {
    last_t_us
        .saturating_add(period_us.saturating_mul(grace))
        .saturating_add(1)
}

/// One protocol payload on the bus timeline. Everything that arrives,
/// is generated, injected, or reacted with enters the kernel as one of these;
/// the delivery path and the timestamp ordering do not depend on protocol.
#[derive(Clone, Debug)]
pub(crate) enum BusFrame {
    Can(CanFrame),
    Fr(crate::trace::FrRow),
    Eth {
        frame: crate::eth::EthFrame,
        /// SOME/IP sends guard against reacting to their own frame; carry
        /// the flag through the queue so deferral does not weaken it.
        send_guard: bool,
    },
}

/// Heap entry ordered by `(timestamp, sequence)`. Sequence is assigned at
/// enqueue time, so producers that ran earlier win ties and reactions made
/// while draining an event sort after the batch they reacted to.
struct QueuedFrame {
    t_us: u64,
    seq: u64,
    frame: BusFrame,
}

impl PartialEq for QueuedFrame {
    fn eq(&self, other: &Self) -> bool {
        (self.t_us, self.seq) == (other.t_us, other.seq)
    }
}

impl Eq for QueuedFrame {}

impl PartialOrd for QueuedFrame {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for QueuedFrame {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.t_us, self.seq).cmp(&(other.t_us, other.seq))
    }
}

/// Timestamp-ordered kernel event queue: protocol frames ordered by
/// `(t_us, seq)`. Every producer (log/hardware source, generators, replay
/// blocks, panel / script / trigger actions) pushes here, and the step drains
/// it in bus-time order through one delivery path.
///
/// Most batches arrive already nondecreasing (a log replay, a generator's
/// slots, timer/source ticks), so the queue starts as a deque that appends in
/// O(1). Only an out-of-order push converts it to a binary heap; replay Fast
/// batches therefore never pay `O(log n)` moves for every frame.
pub(crate) struct FrameQueue {
    mode: QueueMode,
    next_seq: u64,
}

enum QueueMode {
    Ordered {
        deque: std::collections::VecDeque<QueuedFrame>,
        last_t: u64,
    },
    Heap(std::collections::BinaryHeap<std::cmp::Reverse<QueuedFrame>>),
}

impl Default for FrameQueue {
    fn default() -> Self {
        Self {
            mode: QueueMode::Ordered {
                deque: std::collections::VecDeque::new(),
                last_t: 0,
            },
            next_seq: 0,
        }
    }
}

impl FrameQueue {
    pub(crate) fn clear(&mut self) {
        self.mode = QueueMode::Ordered {
            deque: std::collections::VecDeque::new(),
            last_t: 0,
        };
        self.next_seq = 0;
    }

    #[inline]
    pub(crate) fn push(&mut self, t_us: u64, frame: BusFrame) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        let entry = QueuedFrame { t_us, seq, frame };
        if let QueueMode::Ordered { deque, last_t } = &self.mode
            && !deque.is_empty()
            && t_us < *last_t
        {
            let old = std::mem::replace(
                &mut self.mode,
                QueueMode::Ordered {
                    deque: std::collections::VecDeque::new(),
                    last_t: 0,
                },
            );
            let QueueMode::Ordered { deque: old, .. } = old else {
                unreachable!();
            };
            let mut heap = std::collections::BinaryHeap::with_capacity(old.len() + 1);
            for item in old {
                heap.push(std::cmp::Reverse(item));
            }
            self.mode = QueueMode::Heap(heap);
        }
        match &mut self.mode {
            QueueMode::Ordered { deque, last_t } => {
                if t_us > *last_t {
                    *last_t = t_us;
                }
                deque.push_back(entry);
            }
            QueueMode::Heap(heap) => heap.push(std::cmp::Reverse(entry)),
        }
    }

    #[inline]
    pub(crate) fn next_t(&self) -> Option<u64> {
        match &self.mode {
            QueueMode::Ordered { deque, .. } => deque.front().map(|entry| entry.t_us),
            QueueMode::Heap(heap) => heap.peek().map(|entry| entry.0.t_us),
        }
    }

    #[inline]
    pub(crate) fn pop(&mut self) -> Option<(u64, BusFrame)> {
        let entry = match &mut self.mode {
            QueueMode::Ordered { deque, .. } => deque.pop_front(),
            QueueMode::Heap(heap) => heap.pop().map(|entry| entry.0),
        }?;
        let empty = self.is_empty();
        if empty && matches!(self.mode, QueueMode::Heap(_)) {
            // A drained batch starts fresh: the next step's producers are
            // usually ordered again, so do not carry the heap fallback for
            // the rest of the run.
            self.mode = QueueMode::Ordered {
                deque: std::collections::VecDeque::new(),
                last_t: 0,
            };
        }
        Some((entry.t_us, entry.frame))
    }

    pub(crate) fn is_empty(&self) -> bool {
        match &self.mode {
            QueueMode::Ordered { deque, .. } => deque.is_empty(),
            QueueMode::Heap(heap) => heap.is_empty(),
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        match &self.mode {
            QueueMode::Ordered { deque, .. } => deque.len(),
            QueueMode::Heap(heap) => heap.len(),
        }
    }
}

impl BusCore {
    /// Whether a generator entry's node-role gate lets it transmit. Entries
    /// with no declared node are unconstrained.
    pub(super) fn generator_gate_open(&self, channel: usize, node: &str) -> bool {
        node.is_empty()
            || Self::role_in(&self.can_cluster_ids, &self.can_node_roles, channel, node)
                == NodeRole::Simulated
    }

    /// Whether a CAN generator entry is silenced by the loaded replay log.
    fn can_generator_muted(&self, tx: &TxMsg) -> bool {
        matches!(self.mode, Mode::Replay)
            && (!self.replay_generators
                || self.replay_scan_pending
                || self.replay_ids.contains(&(tx.channel, tx.id)))
    }

    /// Whether a FlexRay generator entry is silenced by the loaded replay log.
    fn fr_generator_muted(&self, tx: &FrTxMsg) -> bool {
        matches!(self.mode, Mode::Replay)
            && (!self.replay_generators
                || self.replay_scan_pending
                || self.replay_fr_ids.contains(&(tx.bus, tx.slot)))
    }

    /// Admits one node-emitted frame into the step's shared reaction budget
    /// across CAN, FlexRay and Ethernet; warns once on the first drop. Calls
    /// outside a step (tests, direct helpers) are not budgeted.
    pub(super) fn admit_node_reaction(&mut self) -> bool {
        if !self.in_step {
            return true;
        }
        if self.step_node_reactions >= MAX_NODE_REACTIONS_PER_STEP {
            if !self.step_reaction_warned {
                self.step_reaction_warned = true;
                self.write_push(
                    WriteKind::Warning,
                    format!(
                        "node reaction limit ({MAX_NODE_REACTIONS_PER_STEP}/step) reached; \
                         extra frames were dropped — a handler is probably sending the frame it receives"
                    ),
                );
            }
            return false;
        }
        self.step_node_reactions += 1;
        true
    }

    /// Adds one generated FlexRay row to the kernel queue and, while
    /// simulating, transmits it on any attached wire first.
    pub(super) fn emit_fr_row(
        &mut self,
        bus: u8,
        slot: u16,
        cycle: u8,
        payload: Vec<u8>,
        t_us: u64,
    ) {
        if !matches!(self.mode, Mode::Replay) {
            match self.hw.write_fr(bus, slot, &payload) {
                Ok(()) => {
                    self.fr_tx_errors.remove(&bus);
                }
                Err(error) => {
                    if self.fr_tx_errors.insert(bus) {
                        self.write_push(
                            WriteKind::Warning,
                            format!("FR{bus} transmit refused: {error}"),
                        );
                    }
                }
            }
        }
        let row = crate::trace::FrRow {
            bus,
            t_us,
            ab: 2,
            slot,
            cycle,
            payload,
            header_crc: 0,
            flags: 0,
            name: None,
        };
        self.pending.push(t_us, BusFrame::Fr(row));
    }

    /// Validates and queues one script/trigger FlexRay send on the kernel
    /// timeline. `node_id == 0` is a trigger/panel origin (no node log for a
    /// refusal and no reaction-budget charge); a real node's send counts
    /// against the shared per-step reaction budget.
    pub(super) fn queue_fr_from_script(
        &mut self,
        node_id: u64,
        bus: u8,
        slot: u16,
        data: Vec<u8>,
        at_us: u64,
    ) {
        if node_id != 0 && !self.admit_node_reaction() {
            return;
        }
        let known = self.fr_dbs.contains_key(&bus) || self.hw.fr_watches.contains_key(&bus);
        if !known {
            if let Some(node) = self.nodes.iter_mut().find(|node| node.id == node_id) {
                node.note(format!(
                    "[fr_send] dropped: FR{bus} is not a configured bus (load a cluster description or attach a watch first)"
                ));
            }
            return;
        }
        let declared = self.fr_dbs.get(&bus).and_then(|db| {
            db.frame_ix_of_slot(slot)
                .and_then(|ix| db.frame_index(ix))
                .map(|frame| frame.length as usize)
        });
        let payload = match declared {
            Some(width) if data.len() > width => {
                if let Some(node) = self.nodes.iter_mut().find(|node| node.id == node_id) {
                    node.note(format!(
                        "[fr_send] dropped: FR{bus} slot {slot} declares {width} bytes, script supplied {}",
                        data.len()
                    ));
                }
                return;
            }
            Some(width) => {
                let mut payload = data;
                payload.resize(width, 0);
                payload
            }
            None => data,
        };
        let cycle = self
            .fr_dbs
            .get(&bus)
            .map_or(0, |db| crate::generator::fr_cycle_at(db, at_us));
        self.emit_fr_row(bus, slot, cycle, payload, at_us);
    }

    /// Queues every node `fr_send` output collected by one dispatch run.
    pub(super) fn queue_fr_sends(&mut self, sends: Vec<(u64, u8, u16, Vec<u8>)>, at_us: u64) {
        for (node_id, bus, slot, data) in sends {
            self.queue_fr_from_script(node_id, bus, slot, data, at_us);
        }
    }

    /// Receives an Ethernet frame that has no live wire destination: during
    /// a step it joins the kernel queue (ordered with every other protocol),
    /// outside a step (an idle command) it ingests synchronously so snapshot
    /// readers see the result immediately.
    pub(super) fn inject_eth(&mut self, frame: crate::eth::EthFrame) {
        if self.in_step {
            let send_guard = self.someip_send_guard;
            self.pending
                .push(frame.t_us, BusFrame::Eth { frame, send_guard });
        } else {
            self.ingest_eth(frame);
        }
    }

    /// Earliest bus instant with time-driven work that must wake the core.
    ///
    /// In Simulation every producer shares the bus timeline: sources,
    /// periodic generators (CAN and FlexRay), replay blocks, script timers
    /// and the timeout/spec watchdogs. In Replay the log's own timestamps
    /// own the timeline: simulated producers may only advance when a log
    /// event advances the bus clock, so the next log event (or the log's end)
    /// is the only scheduled item.
    pub(crate) fn next_bus_deadline(&self) -> Option<u64> {
        if !self.measuring || self.trace_paused {
            return None;
        }
        if matches!(self.mode, Mode::Replay) {
            let mut due = match (self.source.next_event_us(), self.pending.next_t()) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            if let Some(t) = self.calibration.next_deadline(self.sim_t_us) {
                due = Some(due.map_or(t, |cur| cur.min(t)));
            }
            return due;
        }
        let mut due: Option<u64> = self.source.next_event_us();
        if let Some(t) = self.pending.next_t() {
            due = Some(due.map_or(t, |cur| cur.min(t)));
        }
        let mut note = |t: u64| {
            due = Some(due.map_or(t, |cur| cur.min(t)));
        };
        // One-shot intents queued by commands, panel actions or triggers
        // land at the current bus time on the next step.
        if !self.injected.is_empty()
            || !self.panel_frames.is_empty()
            || !self.panel_fr_frames.is_empty()
            || !self.pending_panel_actions.is_empty()
        {
            note(self.sim_t_us);
        }
        for tx in &self.tx_list {
            if !tx.active
                || tx.cycle_us == 0
                || !self.generator_gate_open(tx.channel as usize, &tx.node)
                || self.can_generator_muted(tx)
            {
                continue;
            }
            let t = if matches!(self.mode, Mode::Replay) && tx.next_t_us == 0 {
                self.sim_t_us
            } else {
                tx.next_t_us
            };
            note(t);
        }
        for tx in &self.fr_tx_list {
            if !tx.active || tx.cycle_us == 0 || self.fr_generator_muted(tx) {
                continue;
            }
            let t = if matches!(self.mode, Mode::Replay) && tx.next_t_us == 0 {
                self.sim_t_us
            } else {
                tx.next_t_us
            };
            note(t);
        }
        for block in &self.replay_blocks {
            if let Some(t) = block.next_due_us() {
                note(t);
            }
        }
        for node in &self.nodes {
            if node.running()
                && let Some(t) = node.next_timer_due(self.sim_t_us)
            {
                note(t);
            }
        }
        if let Some(t) = self.next_watch_us() {
            note(t);
        }
        if let Some(t) = self.calibration.next_deadline(self.sim_t_us) {
            note(t);
        }
        due
    }

    /// Next bus instant at which a time-based watchdog changes verdict: a
    /// message past its silence grace (spec or timeout trigger), a SOME/IP
    /// request deadline, or an NM state transition. `None` when no watchdog
    /// has a message to judge. Deadlines already reached are omitted because
    /// the current step has already evaluated them.
    pub(super) fn next_watch_us(&self) -> Option<u64> {
        let now = self.sim_t_us;
        let grace = self.last_grace;
        let mut earliest: Option<u64> = None;
        let mut note = |due: u64| {
            if due > now {
                earliest = Some(earliest.map_or(due, |cur| cur.min(due)));
            }
        };
        for trigger in &self.triggers {
            if !trigger.enabled {
                continue;
            }
            match &trigger.cond {
                TriggerCond::CycleTimeout { ch, id } => {
                    if let Some(agg) = self
                        .aggs
                        .values()
                        .find(|agg| agg.channel == *ch && agg.id == *id)
                        && let Some(period) = self.dbc_cycle_us(*ch, *id)
                        && period > 0
                    {
                        note(silence_deadline(agg.last_t_us, period, grace));
                    }
                }
                TriggerCond::FrTimeout { bus, slot } => {
                    if let Some(last) = self
                        .fr_aggs
                        .values()
                        .filter(|agg| agg.bus == *bus && agg.slot == *slot)
                        .map(|agg| agg.last_t_us)
                        .max()
                        && let Some(period) = self.fr_slot_period_us(*bus, *slot)
                        && period > 0
                    {
                        note(silence_deadline(last, period, grace));
                    }
                }
                _ => {}
            }
        }
        if matches!(self.mode, Mode::Virtual) {
            for agg in self.aggs.values() {
                if let Some(period) = self.dbc_cycle_us(agg.channel, agg.id)
                    && period > 0
                {
                    note(silence_deadline(agg.last_t_us, period, grace));
                }
            }
            for ((bus, _slot, occupant), agg) in &self.fr_aggs {
                if let Some(db) = self.fr_dbs.get(bus)
                    && let Some(ix) = occupant.frame_ix()
                    && let Some(frame) = db.frame_index(ix)
                    && db.params.cycle_time_ms > 0.0
                {
                    let declared = (frame.triggering.cycle_repetition.max(1) as f64
                        * db.params.cycle_time_ms
                        * 1e3) as u64;
                    if declared > 0 {
                        note(silence_deadline(agg.last_t_us, declared, grace));
                    }
                }
            }
        }
        for request in &self.someip_pending {
            note(request.deadline_us.saturating_add(1));
        }
        earliest
    }

    /// The wall-clock instant the bus next has work due. `None` means nothing
    /// is scheduled and the host may sleep until a command arrives. Paused or
    /// stopped buses are never due.
    pub(crate) fn next_deadline(&self, now_us: u64) -> Option<u64> {
        if !self.measuring || self.trace_paused {
            return None;
        }
        match self.mode {
            Mode::Virtual => {
                let mut wall = self
                    .next_bus_deadline()
                    .map(|bus| self.pace.wall_for_bus(now_us, self.sim_t_us, bus));
                // Attached adapters have no bus-time event to announce
                // incoming traffic; drain them at a fixed short cadence
                // instead (parked attachments still drain and discard so
                // enabling Real bus does not release a backlog of old frames).
                if self.hw.attached_count() > 0 {
                    let cadence = if self.wants_fast_rx() {
                        HW_RX_POLL_US
                    } else {
                        HW_PARKED_POLL_US
                    };
                    let poll = now_us.saturating_add(cadence);
                    wall = Some(wall.map_or(poll, |deadline| deadline.min(poll)));
                }
                wall
            }
            Mode::Replay => {
                let mut wall: Option<u64> = None;
                let mut note = |w: u64| {
                    wall = Some(wall.map_or(w, |cur| cur.min(w)));
                };
                if self.source.is_done() {
                    // The step that observes the exhausted log finalizes it.
                    note(now_us);
                }
                if let Some(t) = self
                    .next_bus_deadline()
                    .and_then(|t| self.source.wall_deadline_for(t, now_us))
                {
                    note(t);
                }
                if let Some(stop) = self.source.stop_deadline(now_us) {
                    note(stop);
                }
                if !self.pending.is_empty()
                    || !self.injected.is_empty()
                    || !self.panel_frames.is_empty()
                    || !self.panel_fr_frames.is_empty()
                {
                    note(now_us);
                }
                wall
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulation_speed_follows_unpaused_wall_time() {
        let mut pace = Pacemaker::new();
        assert_eq!(pace.advance(1_000, true), (None, 1_000));
        assert_eq!(pace.advance(4_000, true), (None, 3_000));
        // Pause at 4 ms; the resume tick at 90 ms skips the whole pause span
        // and adds no bus time.
        pace.note_pause(4_000);
        assert!(pace.paused());
        assert_eq!(pace.paused_at(), Some(4_000));
        assert_eq!(pace.advance(90_000, true), (Some(86_000), 0));
        assert!(!pace.paused());
        assert_eq!(pace.advance(92_000, true), (None, 2_000));
    }

    #[test]
    fn wall_for_bus_accounts_for_the_unapplied_tick() {
        let mut pace = Pacemaker::new();
        // Fresh run, bus at 0, host asks at wall 1 s: bus time 0 is due now.
        assert_eq!(pace.wall_for_bus(1_000_000, 0, 0), 1_000_000);
        // After a tick at 50 ms, bus 100 ms is 50 ms away.
        assert_eq!(pace.advance(50_000, true), (None, 50_000));
        assert_eq!(pace.wall_for_bus(50_000, 50_000, 100_000), 100_000);
        // Asking at wall 60 ms before the next tick projects the pending
        // 10 ms of bus time, so the deadline stays 100 ms, not 110 ms.
        assert_eq!(pace.wall_for_bus(60_000, 50_000, 100_000), 100_000);
    }

    #[test]
    fn reset_clears_anchor_and_pause() {
        let mut pace = Pacemaker::new();
        pace.advance(10_000, true);
        pace.note_pause(10_000);
        pace.reset();
        assert!(!pace.paused());
        assert_eq!(pace.advance(2_000, true), (None, 2_000));
    }
}
