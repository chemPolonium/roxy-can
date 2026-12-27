//! Trigger evaluation and action running.

use super::*;

impl BusCore {
    /// Folds one accepted frame into every bus-side consumer: the trace
    /// ring, the run counter, the per-bus load rollups, the per-message
    /// aggregates and the subscribed-signal caches. `stride` is the sampling
    /// period the UI currently wants for signal history; everything
    /// else this touches is the bus's own state.
    pub(crate) fn ingest(&mut self, f: CanFrame, stride: u64) {
        self.ingest_inner(f, stride);
        self.trace.enforce_limit(self.trace_limit);
    }

    /// The body of [`Self::ingest`] without the per-frame ring trim. Batch
    /// callers (the Fast replay direct path) trim once after the whole batch.
    pub(super) fn ingest_inner(&mut self, f: CanFrame, stride: u64) {
        self.ingest_inner_with(f, stride, false);
    }

    pub(super) fn ingest_inner_batched(&mut self, f: CanFrame, stride: u64) {
        self.ingest_inner_with(f, stride, true);
    }

    fn ingest_inner_with(&mut self, f: CanFrame, stride: u64, defer_load_prune: bool) {
        self.frame_counter += 1;
        // Error frames included: they occupy the bus and the load view
        // counts them; per-message aggregation below skips them.
        if let Some(load) = self.bus_loads.get_mut(f.channel as usize) {
            if defer_load_prune {
                load.note_frame_deferred(&f);
            } else {
                load.note_frame(&f);
            }
        }
        if f.is_error() {
            // Error frames carry no identifier and no payload; they are
            // intentionally kept out of per-message aggregation.
            self.trace.push(f);
            return;
        }
        self.feed_calibration(&f);
        self.track_e2e(&f);
        let agg = self
            .aggs
            .entry((
                self.can_cluster_ids
                    .get(f.channel as usize)
                    .copied()
                    .unwrap_or(crate::model::ClusterId(f.channel as u32 + 1)),
                f.id,
                f.extended,
            ))
            .or_insert(MessageAgg {
                id: f.id,
                extended: f.extended,
                channel: f.channel,
                dir: f.dir,
                count: 0,
                rx: 0,
                tx: 0,
                last_t_us: 0,
                cycle_us: 0.0,
                min_us: f64::MAX,
                max_us: 0.0,
                jitter_us: 0.0,
                len: f.len,
                data: f.data,
                changed_mask: 0,
                flags: f.flags,
            });
        // Only a strictly later timestamp marks a real cycle. A backwards
        // or repeated one is a discontinuity -- a seek, or an out-of-order
        // log row -- and folding it in would pin `min_us` at zero for the
        // rest of the run. The running average keeps its pre-seek value and
        // resumes blending at the next real interval.
        if agg.count > 0 && f.t_us > agg.last_t_us {
            let dt = (f.t_us - agg.last_t_us) as f64;
            let prev_cycle = agg.cycle_us;
            agg.cycle_us = if agg.count == 1 {
                dt
            } else {
                agg.cycle_us * 0.9 + dt * 0.1
            };
            // Jitter: EMA of the intervals' absolute deviation from the
            // running mean cycle, smoothed like the cycle itself.
            let dev = (dt - prev_cycle).abs();
            agg.jitter_us = if agg.count == 1 {
                dev
            } else {
                agg.jitter_us * 0.9 + dev * 0.1
            };
            if dt < agg.min_us {
                agg.min_us = dt;
            }
            if dt > agg.max_us {
                agg.max_us = dt;
            }
        }
        match f.dir {
            Direction::Rx => agg.rx += 1,
            Direction::Tx => agg.tx += 1,
        }
        let changed_mask = if agg.count == 0 || f.flags.contains(crate::can::frame::FrameFlags::RTR)
        {
            0
        } else {
            let old_len = if agg.flags.contains(crate::can::frame::FrameFlags::RTR) {
                0
            } else {
                usize::from(agg.len).min(crate::can::frame::MAX_CAN_FD_LEN)
            };
            let new_len = usize::from(f.len).min(crate::can::frame::MAX_CAN_FD_LEN);
            let mut mask = 0u64;
            for index in 0..new_len {
                if index >= old_len || agg.data[index] != f.data[index] {
                    mask |= 1u64 << index;
                }
            }
            mask
        };
        agg.count += 1;
        agg.last_t_us = f.t_us;
        agg.channel = f.channel;
        agg.dir = f.dir;
        agg.len = f.len;
        agg.data = f.data;
        agg.changed_mask = changed_mask;
        agg.flags = f.flags;
        self.ingest_subscriptions(&f, stride);
        self.trace.push(f);
    }

    /// Updates the subscriptions fed by this CAN frame directly from the
    /// pre-indexed decode targets: no key strings, decoded-signal structs or
    /// temporary vectors are allocated on the hot path.
    fn ingest_subscriptions(&mut self, f: &CanFrame, stride: u64) {
        if self.sub_index.is_empty() {
            return;
        }
        let ch = f.channel as usize;
        let Some(cluster) = self.can_cluster_ids.get(ch).copied() else {
            return;
        };
        let Some(index) = self.sub_index.get(&(cluster, f.id, f.extended)) else {
            return;
        };
        if index.targets.is_empty() {
            return;
        }
        let plan = index.plan.as_ref();
        let payload = &f.data[..f.len as usize];
        if index.needs_full_decode || index.targets.iter().any(|t| t.read_index.is_none()) {
            let Some(comm) = self.model_comms.get(ch).and_then(|entry| entry.as_ref()) else {
                return;
            };
            let decoded = crate::model::decode_payload_only(comm, plan, payload, &index.wanted);
            for value in decoded {
                let Some(physical) = value.physical else {
                    continue;
                };
                let Some(target) = index.targets.iter().find(|t| t.signal == value.signal) else {
                    continue;
                };
                let Some(entry) = self.subs.get_mut(&target.key) else {
                    continue;
                };
                Self::apply_sub_target(entry, target, physical, value.raw as i64, f.t_us, stride);
            }
            return;
        }
        for target in &index.targets {
            let Some(read_index) = target.read_index else {
                continue;
            };
            let Some(value) = crate::model::decode_plan_read(plan, payload, read_index) else {
                continue;
            };
            let Some(physical) = value.physical else {
                continue;
            };
            let Some(entry) = self.subs.get_mut(&target.key) else {
                continue;
            };
            Self::apply_sub_target(entry, target, physical, value.raw as i64, f.t_us, stride);
        }
    }

    /// Writes one decoded reading into its subscription, reusing the entry's
    /// strings unless the model metadata or enum label actually changed.
    fn apply_sub_target(
        entry: &mut Subscription,
        target: &CanSubTarget,
        physical: f64,
        raw: i64,
        t_us: u64,
        stride: u64,
    ) {
        entry.latest = physical;
        entry.last_raw = raw;
        entry.last_update_us = t_us;
        if entry.unit != target.unit {
            entry.unit.clear();
            entry.unit.push_str(&target.unit);
        }
        if entry.type_tag != target.type_tag {
            entry.type_tag.clear();
            entry.type_tag.push_str(&target.type_tag);
        }
        let label = target
            .values
            .iter()
            .find(|(code, _)| *code == raw)
            .map(|(_, text)| text.as_str());
        if entry.label.as_deref() != label {
            entry.label = label.map(str::to_string);
        }
        entry.push_sample(t_us, physical, stride);
    }

    /// The FlexRay side of [`BusCore::eval_triggers`]: a row folds into the
    /// cluster-keeping conditions before its ingest, so a rule that starts a
    /// recording still captures the frame that fired it.
    pub(crate) fn eval_fr_triggers(&mut self, row: &crate::trace::FrRow, status: &mut String) {
        if self.triggers.is_empty() {
            return;
        }
        let mut fired: Vec<FiredTrigger> = Vec::new();
        for i in 0..self.triggers.len() {
            let now = {
                let t = &self.triggers[i];
                if !t.enabled {
                    continue;
                }
                match &t.cond {
                    TriggerCond::FrFramePresent { bus, slot } => {
                        if row.bus != *bus || row.slot != *slot {
                            continue;
                        }
                        true // latch: once seen, it stays seen
                    }
                    TriggerCond::FrSignalCross {
                        bus,
                        slot,
                        signal,
                        threshold,
                        rising,
                    } => {
                        if row.bus != *bus || row.slot != *slot {
                            continue;
                        }
                        let Some(db) = self.fr_dbs.get(bus) else {
                            continue; // no description for this cluster
                        };
                        match db
                            .frame_ix_at(row.slot, row.cycle, row.ab)
                            .and_then(|frame_ix| {
                                self.model_fr_decoded(row, frame_ix, false)
                                    .unwrap_or_default()
                                    .into_iter()
                                    .find(|d| d.name == *signal)
                            }) {
                            Some(d) => {
                                if *rising {
                                    d.phys >= *threshold
                                } else {
                                    d.phys <= *threshold
                                }
                            }
                            // A slot the description has no frame for, or a
                            // signal it does not declare: no opinion, the
                            // level holds -- same courtesy as the CAN arm.
                            None => continue,
                        }
                    }
                    // Everything else watches CAN frames or is swept by step.
                    _ => continue,
                }
            };
            let t = &mut self.triggers[i];
            let was = t.level;
            t.level = now;
            if now && !was && t.can_fire(row.t_us) {
                t.note_fire(row.t_us);
                fired.push(FiredTrigger {
                    index: i,
                    action: t.action.clone(),
                    at_us: row.t_us,
                });
            }
        }
        // A FlexRay edge has no CAN frame to mirror into a reaction send, and
        // the actions a send could aim at are CAN generator entries: the
        // payload map stays empty, so a `Send` rule is a no-op here.
        self.run_actions(fired, &HashMap::new(), status);
    }
    /// SOME/IP messages are events: every matching message can fire, gated
    /// by the rule's own cooldown/max.
    pub(crate) fn eval_someip_triggers(
        &mut self,
        bus: u8,
        service: u16,
        method: u16,
        message_type: u8,
        at_us: u64,
        status: &mut String,
    ) {
        if self.someip_send_guard || self.triggers.is_empty() {
            return;
        }
        let mut fired: Vec<FiredTrigger> = Vec::new();
        for i in 0..self.triggers.len() {
            let t = &self.triggers[i];
            if !t.enabled {
                continue;
            }
            if !t.cond.someip_matches(bus, service, method, message_type) {
                continue;
            }
            if t.can_fire(at_us) {
                let action = t.action.clone();
                let t = &mut self.triggers[i];
                t.note_fire(at_us);
                fired.push(FiredTrigger {
                    index: i,
                    action,
                    at_us,
                });
            }
        }
        if !fired.is_empty() {
            self.run_actions(fired, &HashMap::new(), status);
        }
    }

    /// E2E anomalies are events, not levels: each gap/jump fires immediately.
    pub(crate) fn eval_e2e_triggers(
        &mut self,
        ch: u8,
        id: u32,
        ext: bool,
        at_us: u64,
        status: &mut String,
    ) {
        if self.triggers.is_empty() {
            return;
        }
        let mut fired: Vec<FiredTrigger> = Vec::new();
        for i in 0..self.triggers.len() {
            let t = &self.triggers[i];
            if !t.enabled {
                continue;
            }
            match &t.cond {
                TriggerCond::E2eIssue {
                    ch: want_ch,
                    id: want_id,
                    ext: want_ext,
                } if *want_ch == ch && *want_id == id && *want_ext == ext => {}
                _ => continue,
            }
            if t.can_fire(at_us) {
                let action = t.action.clone();
                let t = &mut self.triggers[i];
                t.note_fire(at_us);
                fired.push(FiredTrigger {
                    index: i,
                    action,
                    at_us,
                });
            }
        }
        if !fired.is_empty() {
            self.run_actions(fired, &HashMap::new(), status);
        }
    }

    /// The Ethernet side of [`BusCore::eval_triggers`]: a captured flow is
    /// presence-style, so the first matching frame latches the rule for this
    /// run. It runs before the flow folds into the aggregates, so a rule that
    /// starts a recording still captures the frame that fired it.
    pub(crate) fn eval_eth_triggers(&mut self, frame: &crate::eth::EthFrame, status: &mut String) {
        if self.triggers.is_empty() {
            return;
        }
        let mut fired: Vec<FiredTrigger> = Vec::new();
        for i in 0..self.triggers.len() {
            let now = {
                let t = &self.triggers[i];
                if !t.enabled {
                    continue;
                }
                match &t.cond {
                    TriggerCond::EthFlow {
                        bus,
                        ethertype,
                        vlan,
                    } => {
                        frame.bus == *bus
                            && frame.ethertype == *ethertype
                            && vlan.is_none_or(|wanted| frame.vlan == Some(wanted))
                    }
                    _ => continue,
                }
            };
            let t = &mut self.triggers[i];
            let was = t.level;
            t.level = now;
            if now && !was && t.can_fire(frame.t_us) {
                t.note_fire(frame.t_us);
                fired.push(FiredTrigger {
                    index: i,
                    action: t.action.clone(),
                    at_us: frame.t_us,
                });
            }
        }
        if !fired.is_empty() {
            self.run_actions(fired, &HashMap::new(), status);
        }
    }

    /// Folds one frame into every enabled trigger and acts on edges.
    /// Runs as the first thing that happens to a received frame, so a
    /// trigger that starts a recording still captures the frame that
    /// fired it. Status messages an action wants to show go into
    /// `status` (last write wins, as the status bar only has one line).
    pub(crate) fn eval_triggers(&mut self, f: &CanFrame, status: &mut String) {
        if self.triggers.is_empty() {
            return;
        }
        let mut fired: Vec<FiredTrigger> = Vec::new();
        for i in 0..self.triggers.len() {
            // Observe under shared borrows first: acting on an edge
            // needs `self` exclusively, and the two cannot overlap.
            let now = {
                let t = &self.triggers[i];
                if !t.enabled {
                    continue;
                }
                match &t.cond {
                    TriggerCond::SignalCross {
                        ch,
                        id,
                        ext,
                        signal,
                        threshold,
                        rising,
                    } => {
                        if f.channel != *ch || f.id != *id || f.extended != *ext || f.is_error() {
                            // Not this message's frame: the level holds.
                            continue;
                        }
                        // No model on the bus means no opinion, exactly as a
                        // missing database did: the level holds.
                        let Some(decoded) = self.model_can_decoded(f, false) else {
                            continue;
                        };
                        match decoded.into_iter().find(|d| d.name == *signal) {
                            Some(d) => {
                                if *rising {
                                    d.phys >= *threshold
                                } else {
                                    d.phys <= *threshold
                                }
                            }
                            // The condition names a signal the database
                            // lacks -- same courtesy as a missing db.
                            None => continue,
                        }
                    }
                    TriggerCond::IdPresent { ch, id } => {
                        if f.channel != *ch || f.id != *id || f.is_error() {
                            continue;
                        }
                        true // latch: once seen, it stays seen
                    }
                    TriggerCond::ErrorFrame { ch } => {
                        if f.channel != *ch || !f.is_error() {
                            continue;
                        }
                        true
                    }
                    TriggerCond::PayloadMatch {
                        ch,
                        id,
                        ext,
                        offset,
                        mask,
                        value,
                    } => {
                        if f.channel != *ch || f.id != *id || f.extended != *ext || f.is_error() {
                            continue;
                        }
                        let at = usize::from(*offset);
                        at < usize::from(f.len) && (f.data[at] & *mask) == (*value & *mask)
                    }
                    // Not frame conditions: swept once per step in
                    // `eval_timeout_triggers` (cycle silence, system vars),
                    // or per FlexRay row in `eval_fr_triggers`.
                    TriggerCond::CycleTimeout { .. }
                    | TriggerCond::SysVar { .. }
                    | TriggerCond::DerivedSignal { .. }
                    | TriggerCond::FrFramePresent { .. }
                    | TriggerCond::FrSignalCross { .. }
                    | TriggerCond::FrTimeout { .. }
                    | TriggerCond::EthFlow { .. }
                    | TriggerCond::E2eIssue { .. }
                    | TriggerCond::SomeIp { .. } => continue,
                }
            };
            let t = &mut self.triggers[i];
            let was = t.level;
            t.level = now;
            if now && !was && t.can_fire(f.t_us) {
                t.note_fire(f.t_us);
                fired.push(FiredTrigger {
                    index: i,
                    action: t.action.clone(),
                    at_us: f.t_us,
                });
            }
        }
        // A reaction send mirrors the triggering frame: decode it once, and
        // every same-named signal of the target entry's message is encoded
        // over the sent payload.
        let mut mirror: HashMap<String, f64> = HashMap::new();
        if fired
            .iter()
            .any(|f| matches!(f.action, TriggerAction::Send { .. }))
        {
            for d in self.model_can_decoded(f, false).unwrap_or_default() {
                mirror.insert(d.name, d.phys);
            }
        }
        self.run_actions(fired, &mirror, status);
    }

    /// Sweep conditions: evaluated once per measurement step against the
    /// aggregates, not per frame. A message only convicts after it has
    /// been seen once (the Missing verdict takes the same stance), and
    /// the level clears when traffic resumes, so every new dropout is a
    /// fresh edge. `grace` is the spec's missed-cycles tolerance, a
    /// UI setting the bus does not own.
    pub(crate) fn eval_timeout_triggers(&mut self, now_us: u64, grace: u64, status: &mut String) {
        if self.triggers.is_empty() {
            return;
        }
        let mut fired: Vec<FiredTrigger> = Vec::new();
        for i in 0..self.triggers.len() {
            // Level conditions swept once per step: cycle silence against
            // the aggregates, system variables against the live registry.
            let level = match &self.triggers[i].cond {
                TriggerCond::CycleTimeout { ch, id } => {
                    if !self.triggers[i].enabled {
                        continue;
                    }
                    Some(self.timeout_silent(*ch, *id, now_us, grace))
                }
                TriggerCond::FrTimeout { bus, slot } => {
                    if !self.triggers[i].enabled {
                        continue;
                    }
                    Some(self.fr_timeout_silent(*bus, *slot, now_us, grace))
                }
                TriggerCond::DerivedSignal {
                    id,
                    threshold,
                    rising,
                } => {
                    if !self.triggers[i].enabled {
                        continue;
                    }
                    // A lane with no samples yet has no opinion: the level
                    // holds rather than reading a fabricated zero.
                    let Some(runtime) = self.derived.iter().find(|runtime| &runtime.def.id == id)
                    else {
                        continue;
                    };
                    match self.subs.get(&runtime.key) {
                        Some(sub) if !sub.history.is_empty() => Some(if *rising {
                            sub.latest >= *threshold
                        } else {
                            sub.latest <= *threshold
                        }),
                        _ => None,
                    }
                }
                TriggerCond::SysVar {
                    key,
                    threshold,
                    rising,
                } => {
                    if !self.triggers[i].enabled {
                        continue;
                    }
                    let v = self
                        .sysvars
                        .iter()
                        .find(|(d, _)| d.key() == *key)
                        .map(|(_, v)| *v);
                    Some(match v {
                        Some(v) => {
                            if *rising {
                                v >= *threshold
                            } else {
                                v <= *threshold
                            }
                        }
                        // An undefined key reads 0.0 at runtime (see
                        // sys_get): the sweep stays consistent with that.
                        None => {
                            if *rising {
                                0.0 >= *threshold
                            } else {
                                0.0 <= *threshold
                            }
                        }
                    })
                }
                _ => continue,
            };
            let Some(level) = level else {
                continue;
            };
            let t = &mut self.triggers[i];
            let was = t.level;
            t.level = level;
            if level && !was && t.can_fire(now_us) {
                t.note_fire(now_us);
                fired.push(FiredTrigger {
                    index: i,
                    action: t.action.clone(),
                    at_us: now_us,
                });
            }
        }
        // A timeout has no triggering frame, so a reaction send it fires
        // carries nothing to mirror.
        self.run_actions(fired, &HashMap::new(), status);
    }

    /// The spec's own grace comparison decides silence, so a trigger and
    /// the Dropped verdict can never disagree about the same message.
    pub(super) fn timeout_silent(&self, ch: u8, id: u32, now_us: u64, grace: u64) -> bool {
        // Trigger conditions carry no frame class yet: either class's
        // aggregate counts.
        let Some(agg) = self.aggs.values().find(|a| a.channel == ch && a.id == id) else {
            return false; // never seen: no opinion, not a dropout
        };
        let Some(declared) = self.dbc_cycle_us(ch, id) else {
            return false; // no database, message, or declared period
        };
        crate::spec::missing_offender(now_us, agg.last_t_us, declared, grace)
    }

    /// FlexRay silence is judged against the slot's fastest declared
    /// repetition: a slot scheduled every cycle convicts sooner than one
    /// scheduled every fourth.
    pub(super) fn fr_timeout_silent(&self, bus: u8, slot: u16, now_us: u64, grace: u64) -> bool {
        let Some(last) = self
            .fr_aggs
            .values()
            .filter(|agg| agg.bus == bus && agg.slot == slot)
            .map(|agg| agg.last_t_us)
            .max()
        else {
            return false; // never seen: no opinion
        };
        let Some(period) = self.fr_slot_period_us(bus, slot) else {
            return false; // no description or no schedule for the slot
        };
        crate::spec::missing_offender(now_us, last, period, grace)
    }

    pub(super) fn fr_slot_period_us(&self, bus: u8, slot: u16) -> Option<u64> {
        let db = self.fr_dbs.get(&bus)?;
        let cycle_us = (db.params.cycle_time_ms * 1_000.0).round() as u64;
        if cycle_us == 0 {
            return None;
        }
        db.frames
            .iter()
            .filter(|frame| {
                frame.triggering.slot_id == u32::from(slot) && frame.triggering.cycle_repetition > 0
            })
            .map(|frame| cycle_us * u64::from(frame.triggering.cycle_repetition))
            .min()
    }

    /// `0` means every module; any other id must exist.
    fn recorder_targets(&self, target: u32) -> Vec<u32> {
        if target == 0 {
            self.recorders().map(|recorder| recorder.id).collect()
        } else if self.recorders().any(|recorder| recorder.id == target) {
            vec![target]
        } else {
            Vec::new()
        }
    }

    pub(super) fn run_actions(
        &mut self,
        fired: Vec<FiredTrigger>,
        mirror: &HashMap<String, f64>,
        status: &mut String,
    ) {
        for FiredTrigger {
            index,
            action,
            at_us,
        } in fired
        {
            let text = self
                .triggers
                .get(index)
                .map(|t| t.cond.short())
                .unwrap_or_default();
            let (pre_override, post_override) = self
                .triggers
                .get(index)
                .map(|t| (t.pre_frames, t.post_frames))
                .unwrap_or((None, None));
            let label = action.label();
            let target = self
                .triggers
                .get(index)
                .map(|trigger| trigger.recorder)
                .unwrap_or(0);
            let (ok, result) = match action {
                TriggerAction::StartRecording => {
                    let ids = self.recorder_targets(target);
                    if ids.is_empty() {
                        *status = "trigger record target not found".to_string();
                        (false, "recorder not found".to_string())
                    } else {
                        let measuring = self.measuring;
                        let mut started: Vec<String> = Vec::new();
                        for id in &ids {
                            let Some(recorder) = self.recorder_by_id_mut(*id) else {
                                continue;
                            };
                            if !recorder.enabled || recorder.recording {
                                continue;
                            }
                            recorder.recording = true;
                            if measuring {
                                match recorder.open() {
                                    Ok(path) => started.push(path),
                                    Err(error) => {
                                        recorder.recording = false;
                                        *status =
                                            format!("{} record failed: {error}", recorder.name);
                                    }
                                }
                            } else {
                                started.push(String::new());
                            }
                        }
                        if started.is_empty() {
                            (true, "already recording".to_string())
                        } else if measuring {
                            // A fresh recording cancels any pending roll.
                            self.post_roll = None;
                            let total = self.pre_buffer.len();
                            let take = pre_override.unwrap_or(total).min(total);
                            let frames: Vec<CanFrame> =
                                self.pre_buffer.drain(..).skip(total - take).collect();
                            for id in &ids {
                                let Some(recorder) = self.recorder_by_id_mut(*id) else {
                                    continue;
                                };
                                if !recorder.recording {
                                    continue;
                                }
                                for pre in &frames {
                                    if recorder.admits(pre) {
                                        recorder.write_event(&BusEvent::Can(pre));
                                    }
                                }
                            }
                            *status = if started.len() == 1 {
                                format!("trigger started recording to {}", started[0])
                            } else {
                                format!("trigger started {} recorders", started.len())
                            };
                            let result = started
                                .first()
                                .map(|path| format!("recording to {path}"))
                                .unwrap_or_else(|| "recording".to_string());
                            (true, result)
                        } else {
                            *status = "trigger enabled recording for the next start".to_string();
                            (true, "armed for next start".to_string())
                        }
                    }
                }
                TriggerAction::StopRecording => {
                    let ids = self.recorder_targets(target);
                    let recording: Vec<u32> = ids
                        .into_iter()
                        .filter(|id| {
                            self.recorders()
                                .find(|recorder| recorder.id == *id)
                                .is_some_and(|recorder| recorder.recording)
                        })
                        .collect();
                    if recording.is_empty() {
                        (true, "not recording".to_string())
                    } else if self.measuring {
                        // Roll on: the targeted files stay open for the
                        // post-roll, then the step loop closes them.
                        self.post_roll = Some(super::PostRoll {
                            left: post_override.unwrap_or(self.post_frames),
                            recorders: recording,
                        });
                        *status = "trigger stopping after post-roll".to_string();
                        (true, "stopping after post-roll".to_string())
                    } else {
                        for id in &recording {
                            if let Some(recorder) = self.recorder_by_id_mut(*id) {
                                recorder.recording = false;
                            }
                        }
                        *status = "trigger disabled recording".to_string();
                        (true, "recording off".to_string())
                    }
                }
                TriggerAction::Send { ch, id } => {
                    if self.send_one_shot(ch, id, at_us, mirror) {
                        (true, format!("sent 0x{id:X}"))
                    } else {
                        (false, format!("no generator entry for 0x{id:X}"))
                    }
                }
                TriggerAction::SendFr { bus, slot } => {
                    if self.send_fr_one_shot(bus, slot, at_us) {
                        (true, format!("queued FR{bus} slot {slot}"))
                    } else {
                        (false, format!("no FR entry for bus {bus} slot {slot}"))
                    }
                }
                TriggerAction::SendEth { bus, frame, data } => {
                    match self.send_eth_frame(bus, &frame, &data) {
                        Ok(()) => (true, format!("sent ETH{bus} {frame}")),
                        Err(error) => (false, error),
                    }
                }
                TriggerAction::SendSomeIp {
                    bus,
                    service,
                    method,
                    client,
                    session,
                    message_type,
                    data,
                    values,
                    transport,
                    host,
                    port,
                } => {
                    if !self.measuring {
                        (
                            false,
                            "SOME/IP send needs a running measurement".to_string(),
                        )
                    } else {
                        let payload = if values.is_empty() {
                            Ok(data.clone())
                        } else {
                            self.encode_someip_payload(service, method, message_type, &values)
                        };
                        match payload {
                            Ok(payload) => {
                                let session =
                                    self.next_someip_session(bus, service, method, client, session);
                                self.note_someip_request(
                                    bus,
                                    service,
                                    method,
                                    client,
                                    session,
                                    message_type,
                                );
                                if transport.eq_ignore_ascii_case("tcp") {
                                    match send_someip_tcp(
                                        &host,
                                        port,
                                        service,
                                        method,
                                        client,
                                        session,
                                        message_type,
                                        &payload,
                                    ) {
                                        Ok(()) => (
                                            true,
                                            format!(
                                                "sent SOME/IP TCP 0x{service:04X}.0x{method:04X}"
                                            ),
                                        ),
                                        Err(error) => (false, error),
                                    }
                                } else {
                                    let frame = crate::eth::someip::build_udp_frame(
                                        at_us,
                                        bus,
                                        service,
                                        method,
                                        client,
                                        session,
                                        message_type,
                                        &payload,
                                    );
                                    self.someip_send_guard = true;
                                    let sent = self.emit_eth(frame);
                                    self.someip_send_guard = false;
                                    match sent {
                                        Ok(()) => (
                                            true,
                                            format!("sent SOME/IP 0x{service:04X}.0x{method:04X}"),
                                        ),
                                        Err(error) => (false, error),
                                    }
                                }
                            }
                            Err(error) => (false, error),
                        }
                    }
                }
                TriggerAction::InsertMarker => {
                    self.markers.push(at_us);
                    if self.markers.len() > self.marker_cap {
                        self.markers.remove(0);
                    }
                    (true, "marker inserted".to_string())
                }
                TriggerAction::ClearTrace => {
                    self.trace.clear();
                    self.fr_trace.clear();
                    self.eth_trace.clear();
                    self.publish_trace();
                    // Clearing the view is also the re-arm: appearance
                    // watches fire again on their next occurrence.
                    for t in &mut self.triggers {
                        t.rearm();
                    }
                    *status = "trigger cleared the trace".to_string();
                    (true, "trace cleared".to_string())
                }
                TriggerAction::SetSysVar { key, value } => {
                    if self.sysvar_write(&key, value) {
                        (true, format!("set {key} = {value}"))
                    } else {
                        (false, format!("unknown variable {key}"))
                    }
                }
                TriggerAction::RunScript { name, value } => {
                    if !self.measuring {
                        (false, format!("\"{name}\" needs a running measurement"))
                    } else if self.pending_panel_actions.len() >= 32 {
                        (false, "too many queued script actions".to_string())
                    } else {
                        self.pending_panel_actions.push((name.clone(), value));
                        (true, format!("queued \"{name}\""))
                    }
                }
            };
            self.trigger_fires.push_back(crate::trigger::TriggerFire {
                index,
                at_us,
                text: text.clone(),
                action: label.clone(),
                result: result.clone(),
                ok,
            });
            if self.trigger_fires.len() > TRIGGER_FIRE_CAP {
                self.trigger_fires.pop_front();
            }
            self.write_push(
                if ok {
                    WriteKind::Info
                } else {
                    WriteKind::Warning
                },
                format!("trigger {}: {text} -> {label}: {result}", index + 1),
            );
        }
    }

    /// Transmits one frame from the generator entry `(ch, id)`, stamped
    /// `at_us`. The frame goes onto `buf`, so the running tick processes
    /// it exactly like received traffic -- trace, aggregates, load,
    /// recording -- and the trigger evaluator sees it too. That is safe:
    /// every frame-driven condition latches on the frame it matched, so
    /// a rule reacting to its own output cannot loop.
    ///
    /// `mirror` carries the triggering frame's decoded signal values: every
    /// entry whose name matches a signal of the target message is encoded
    /// over the payload, turning a reaction send into a gateway hop. A
    /// periodic send of the same entry passes an empty map and keeps its
    /// own base bytes and waveforms.
    /// Queues one whole FlexRay entry, encoded at the firing instant. It
    /// lands with the next step's generator block, exactly like a script's
    /// `fr_send`, so a reaction cannot outrun the frame that caused it.
    pub(super) fn send_fr_one_shot(&mut self, bus: u8, slot: u16, at_us: u64) -> bool {
        let Some(i) = self
            .fr_tx_list
            .iter()
            .position(|t| t.bus == bus && t.slot == slot)
        else {
            return false;
        };
        let tx = &self.fr_tx_list[i];
        let payload = self
            .fr_models
            .get(&bus)
            .and_then(|runtime| {
                let cluster = *self.fr_cluster_ids.get(&bus)?;
                crate::generator::fr_tx_payload_with_model(
                    cluster,
                    &runtime.comm,
                    &runtime.plans,
                    tx,
                    at_us,
                )
            })
            .unwrap_or_else(|| tx.data.clone());
        self.queue_fr_from_script(0, bus, slot, payload, at_us);
        true
    }
}
