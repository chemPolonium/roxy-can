use crate::can::frame::CanFrame;
#[cfg(test)]
use crate::log::vec_stream::VecStream;
use crate::source::{FrameSource, FrameStream};

/// Frames emitted by a single `poll` before we hand control back to the UI.
/// Bounds worst-case page-fault work when a high playback speed crosses a
/// dense stretch of the log; anything left over fires on the next poll.
const MAX_POLL_FRAMES: usize = 8_192;

/// Fast is a bulk drain, not a paced view: a larger batch amortizes the
/// per-step work (host inputs, trace publish, load rollups) over more
/// frames. Still bounded, so commands and the 10 Hz state publish get a
/// turn between batches.
const FAST_POLL_FRAMES: usize = 32_768;

pub struct ReplaySource {
    stream: Box<dyn FrameStream>,
    /// Wall-clock time of the last poll; gaps (pauses) are skipped via
    /// `shift_time` so they never advance the pacing clock.
    last: Option<u64>,
    /// Pacing clock in log microseconds. At finite speed it is the permission
    /// horizon; `end_step` rebases it on delivered data when a step is cut
    /// short, so it never runs ahead of due but undelivered events.
    pos_us: f64,
    /// Finite playback multiplier. Fast is a separate mode, never infinity.
    speed: f64,
    /// Fast drains the log without wall pacing, in budgeted batches.
    fast: bool,
    /// Log time of the freshest event handed to the bus.
    delivered_us: Option<u64>,
    /// Transport/anchor position: the permission boundary actually reached.
    /// At finite speed it follows `pos_us`; in Fast it follows delivered data
    /// and parks on `limit` once that window is fully read.
    cursor_us: u64,
    /// Latched when the underlying stream reports EOF via `peek_t`. Held as
    /// a flag because `is_done(&self)` cannot call the `&mut self` peek.
    done: bool,
    /// The log time of the next undelivered event, cached so the event
    /// loop's `next_deadline` can read it without `&mut` access to the
    /// stream. Refreshed everywhere the pacing advances.
    next_t: Option<u64>,
    /// Play-to / Play-for target: events past this log time are held back.
    limit: Option<u64>,
}

impl ReplaySource {
    pub fn new(stream: Box<dyn FrameStream>) -> Self {
        let mut src = ReplaySource {
            stream,
            last: None,
            pos_us: 0.0,
            speed: 1.0,
            fast: false,
            delivered_us: None,
            cursor_us: 0,
            done: false,
            next_t: None,
            limit: None,
        };
        src.refresh_next();
        src
    }

    /// Convenience constructor for tests and small in-memory captures.
    #[cfg(test)]
    pub fn from_frames(frames: Vec<CanFrame>) -> Self {
        Self::new(Box::new(VecStream::new(frames)))
    }

    fn refresh_next(&mut self) {
        // The replay clock ends when both frame kinds run out; a pure
        // FlexRay log has no CAN timestamps at all.
        let can = self.stream.peek_t();
        let fr = self.stream.peek_fr_t();
        let eth = self.stream.peek_eth_t();
        self.next_t = [can, fr, eth].into_iter().flatten().min();
    }

    /// Latches EOF once no stream kind has a frame left. Called after each
    /// poll pass so the deadline and the done check see drained FR/ETH rows
    /// without waiting for one more lap.
    fn latch_done(&mut self) {
        if self.stream.peek_t().is_none()
            && self.stream.peek_fr_t().is_none()
            && self.stream.peek_eth_t().is_none()
        {
            self.done = true;
        }
    }

    /// The log time this step may read up to. Fast has no wall-paced horizon,
    /// only the hard target (or EOF); finite playback is capped by both.
    fn permission(&self) -> u64 {
        if self.fast {
            self.limit.unwrap_or(u64::MAX)
        } else {
            (self.pos_us as u64).min(self.limit.unwrap_or(u64::MAX))
        }
    }

    /// A Fast cursor follows delivered data, but must also park on a hard
    /// target once that window has no events left. This is what makes
    /// Play-for at Fast report the requested endpoint even in a silent tail.
    fn settle_fast_cursor(&mut self) {
        // `delivered_us` is the newest event across CAN/FR/ETH. A budget cut
        // in one stream may leave an earlier event pending in another, so the
        // cursor must not pass `next_t`.
        if let Some(delivered) = self.delivered_us {
            let safe = self.next_t.map_or(delivered, |next| delivered.min(next));
            self.cursor_us = self.cursor_us.max(safe);
        }
        if let Some(limit) = self.limit
            && self.next_t.is_none_or(|next| next > limit)
        {
            self.cursor_us = self.cursor_us.max(limit);
        }
    }
}

impl FrameSource for ReplaySource {
    fn poll(&mut self, now_us: u64, out: &mut Vec<CanFrame>) {
        if !self.fast {
            let prev = self.last.unwrap_or(now_us);
            self.pos_us += now_us.saturating_sub(prev) as f64 * self.speed;
            // A delayed host lap may ask for far more log time than the
            // pending target allows. Clamp the pacing clock at the limit so
            // the stop check and the displayed cursor both land exactly on
            // the requested endpoint, not one lap past it.
            if let Some(limit) = self.limit {
                self.pos_us = self.pos_us.min(limit as f64);
            }
            self.cursor_us = self.pos_us as u64;
        }
        self.last = Some(now_us);
        let permission = self.permission();
        let budget = if self.fast {
            FAST_POLL_FRAMES
        } else {
            MAX_POLL_FRAMES
        };
        while out.len() < budget {
            match self.stream.peek_t() {
                Some(t) if t <= permission => match self.stream.next_frame() {
                    Some(f) => {
                        self.delivered_us = Some(f.t_us);
                        out.push(f);
                    }
                    // peek_t promised a frame; treat a miss as EOF but let
                    // the FlexRay side below decide `done`.
                    None => break,
                },
                Some(_) => break,
                None => break, // CAN EOF; FR rows may still be due
            }
        }
        // The done latch fires only when neither stream side has
        // anything left, so a pure FlexRay replay runs its full length.
        // The rows themselves drain through `poll_fr`.
        self.latch_done();
        self.refresh_next();
        if self.fast {
            self.settle_fast_cursor();
        }
    }

    fn end_step(&mut self, now_us: u64) {
        // Strict data priority: if this step stopped with due events still
        // inside the permission window, it was cut short by the per-step
        // budget. Rebase the pacing clock on delivered data; do not carry a
        // lead into the next step. Silence never triggers this because the
        // next event lies beyond the permission.
        let permission = self.permission();
        if self.next_t.is_some_and(|next| next <= permission) {
            if let Some(delivered) = self.delivered_us {
                // Another event kind may have been drained further than the
                // earliest still-pending one; stop the cursor at `next_t` so
                // it never claims a timestamp that was not delivered.
                let base = self.next_t.map_or(delivered, |next| delivered.min(next));
                self.pos_us = base as f64;
                self.cursor_us = base;
            }
            self.last = Some(now_us);
        }
        if self.fast {
            self.settle_fast_cursor();
        }
    }

    fn is_done(&self) -> bool {
        self.done
    }

    fn shift_time(&mut self, us: u64) {
        if let Some(l) = self.last.as_mut() {
            *l += us;
        }
    }

    fn set_speed(&mut self, s: f64, fast: bool) {
        // Fast is a mode: it must not enter the clock arithmetic, or
        // target/position checks lose meaning.
        if fast {
            self.fast = true;
            self.last = None;
            return;
        }
        if self.fast {
            // Leaving Fast continues from the cursor, not from an earlier
            // data frame: a Fast play-for may have parked on a silent target.
            self.pos_us = self.cursor_us as f64;
            self.last = None;
        }
        self.fast = false;
        self.speed = s.max(0.01);
    }

    fn set_poll_limit(&mut self, limit: Option<u64>) {
        self.limit = limit;
    }

    fn poll_limit_reached(&self, target: u64) -> bool {
        if self.fast {
            // Fast has no meaningful pacing clock to compare. The next
            // undelivered event is the proof: once it lies past the target,
            // or nothing is left, every event inside the window was read.
            return self.next_t.is_none_or(|next| next > target);
        }
        self.pos_us as u64 >= target
    }

    fn position(&self) -> Option<u64> {
        // The cursor is the permission boundary actually reached. At finite
        // speed it advances through silence; on a budget cut `end_step`
        // rebases it on delivered data. So it never claims unread events.
        if self.done
            && let Some(duration) = self.stream.duration_us()
        {
            return Some(duration.max(self.delivered_us.unwrap_or(0)));
        }
        Some(
            self.limit
                .map_or(self.cursor_us, |limit| self.cursor_us.min(limit)),
        )
    }

    fn poll_fr(&mut self, _now_us: u64, out: &mut Vec<crate::trace::FrRow>) {
        // The permission is the same one the CAN loop paced against, so
        // FR rows stream in log order interleaved with the CAN frames.
        let permission = self.permission();
        self.stream.poll_fr_rows(permission, out);
        if let Some(row) = out.last() {
            self.delivered_us = Some(row.t_us);
        }
        self.refresh_next();
        self.latch_done();
    }

    fn poll_eth(&mut self, _now_us: u64, out: &mut Vec<crate::eth::EthFrame>) {
        let permission = self.permission();
        self.stream.poll_eth_frames(permission, out);
        if let Some(frame) = out.last() {
            self.delivered_us = Some(frame.t_us);
        }
        self.refresh_next();
        self.latch_done();
    }

    fn duration(&self) -> Option<u64> {
        self.stream.duration_us()
    }

    fn next_event_us(&self) -> Option<u64> {
        if self.done { None } else { self.next_t }
    }

    fn wall_deadline_for(&self, bus_us: u64, now_us: u64) -> Option<u64> {
        if self.done {
            return None;
        }
        if self.fast {
            // Fast has no wall pacing; keep reading in budgeted batches
            // while events remain inside the hard target.
            let permission = self.limit.unwrap_or(u64::MAX);
            return (bus_us <= permission).then_some(now_us);
        }
        // Log time accrues at `speed` wall microseconds per log microsecond:
        // the wall wait for the event is the remaining log span, scaled.
        let base = self.last.unwrap_or(now_us);
        let remaining = ((bus_us as f64 - self.pos_us).max(0.0)) / self.speed;
        Some(base + remaining as u64)
    }

    fn stop_deadline(&self, now_us: u64) -> Option<u64> {
        let target = self.limit?;
        if self.fast {
            // Fast has no pacing clock: the stop check runs as soon as the
            // window's events are drained, so the next wake is immediate.
            return Some(now_us);
        }
        self.wall_deadline_for(target, now_us).or(Some(now_us))
    }
}

impl ReplaySource {
    /// Wall-clock instant of the next undelivered log event (test helper and
    /// the pre-kernel scheduling shape).
    #[cfg(test)]
    fn next_deadline(&self, now_us: u64) -> Option<u64> {
        if self.done {
            return None;
        }
        let next_log = self.next_t?;
        if self.fast {
            let permission = self.limit.unwrap_or(u64::MAX);
            return (next_log <= permission).then_some(now_us);
        }
        self.wall_deadline_for(next_log, now_us)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::can::frame::{FrameFlags, MAX_CAN_FD_LEN};

    fn frame(t_us: u64) -> CanFrame {
        CanFrame {
            t_us,
            channel: 0,
            id: 0x100,
            extended: false,
            len: 8,
            data: [0; MAX_CAN_FD_LEN],
            dir: crate::can::frame::Direction::Rx,
            flags: FrameFlags::NONE,
        }
    }

    #[test]
    fn pause_shift_stops_the_replay_clock() {
        let mut src = ReplaySource::from_frames(vec![frame(0), frame(100_000), frame(200_000)]);
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        assert_eq!(out.len(), 1, "first frame at t=0");
        src.shift_time(500_000);
        out.clear();
        src.poll(1_500_000, &mut out);
        assert!(out.is_empty(), "paused time must not emit frames");
        src.poll(1_600_000, &mut out);
        assert_eq!(out.len(), 1, "resumes exactly where it stopped");
    }

    #[test]
    fn speed_scales_the_virtual_clock() {
        let mut src = ReplaySource::from_frames(vec![frame(0), frame(100_000), frame(200_000)]);
        src.set_speed(2.0, false);
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        assert_eq!(out.len(), 1, "first frame at t=0");
        out.clear();
        // 50 ms of wall time at 2x covers 100 ms of log time.
        src.poll(1_050_000, &mut out);
        assert_eq!(
            out.len(),
            1,
            "2x speed emits the 100ms frame twice as early"
        );
        out.clear();
        src.set_speed(0.5, false);
        src.poll(1_150_000, &mut out);
        // 100ms wall at 0.5x adds 50ms: pos=150ms, nothing new.
        assert!(out.is_empty(), "slowing down mid-replay is continuous");
        src.poll(1_250_000, &mut out);
        assert_eq!(out.len(), 1, "final frame once pos reaches 200ms");
    }

    #[test]
    fn leaving_fast_restarts_from_delivered_data() {
        let mut src = ReplaySource::from_frames(vec![
            frame(0),
            frame(100_000),
            frame(200_000),
            frame(300_000),
        ]);
        src.set_speed(1.0, true);
        src.set_poll_limit(Some(100_000));
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        assert_eq!(out.len(), 2, "fast burst stops at the poll limit");

        src.set_poll_limit(None);
        src.set_speed(2.0, false);
        out.clear();
        // The first finite poll only re-anchors the wall clock; the next one
        // advances 50 ms of wall time, which at 2x is the 100 ms still owed.
        src.poll(1_000_000, &mut out);
        assert!(out.is_empty(), "the new speed starts from delivered data");
        src.poll(1_050_000, &mut out);
        assert_eq!(out.len(), 1, "2x resumes at a finite pace");
        assert_eq!(out[0].t_us, 200_000);
    }

    /// Strict data priority: when a step stops on the frame budget, the
    /// pacing clock is rebased on delivered data instead of carrying the
    /// wall-time lead into the next step.
    #[test]
    fn strict_data_priority_rebases_after_a_budget_cut() {
        let frames: Vec<CanFrame> = (0..(MAX_POLL_FRAMES as u64 + 100))
            .map(|i| frame(i * 1_000))
            .collect();
        let mut src = ReplaySource::from_frames(frames);
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out); // anchors the clock, delivers t=0
        out.clear();
        src.poll(11_000_000, &mut out); // 10 s of log, but only 8192 frames
        assert_eq!(out.len(), MAX_POLL_FRAMES, "one step is budgeted");
        assert_eq!(src.next_t, Some(8_193_000), "the next frame is still due");
        src.end_step(11_000_000);
        assert_eq!(
            src.position(),
            Some(8_192_000),
            "the cursor rebased on the last delivered frame"
        );

        out.clear();
        src.poll(11_005_000, &mut out);
        src.end_step(11_005_000);
        assert_eq!(
            out.first().map(|f| f.t_us),
            Some(8_193_000),
            "the next step continues at the pending frame, not from the wall lead"
        );
        assert_eq!(src.position(), Some(8_197_000));
    }

    /// Silence is not backlog: the cursor may cross it, and no data-priority
    /// rebase happens until a due event is actually left behind.
    #[test]
    fn silence_advances_the_cursor_without_a_rebase() {
        let mut src = ReplaySource::from_frames(vec![frame(200_000)]);
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        src.end_step(1_000_000);
        assert!(out.is_empty());
        assert_eq!(src.position(), Some(0));

        src.poll(1_100_000, &mut out);
        src.end_step(1_100_000);
        assert_eq!(
            src.position(),
            Some(100_000),
            "the cursor crosses the silent gap"
        );

        src.poll(1_300_000, &mut out);
        src.end_step(1_300_000);
        assert_eq!(out.len(), 1);
        assert_eq!(src.delivered_us, Some(200_000));
    }

    /// A Fast play-for may stop in a silent stretch. The cursor must park on
    /// the requested endpoint, not snap back to the last delivered event when
    /// the pause clears the poll limit.
    #[test]
    fn fast_play_for_parks_on_a_silent_target() {
        let mut src = ReplaySource::from_frames(vec![frame(253_000_000)]);
        src.set_speed(1.0, true);
        src.set_poll_limit(Some(10_000_000));
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        src.end_step(1_000_000);
        assert!(out.is_empty(), "the first event sits past the target");
        assert_eq!(
            src.position(),
            Some(10_000_000),
            "the cursor parks on the target"
        );
        assert!(src.poll_limit_reached(10_000_000));

        src.set_poll_limit(None);
        assert_eq!(
            src.position(),
            Some(10_000_000),
            "clearing the limit keeps the reached cursor"
        );
    }

    #[test]
    fn exposes_position_and_duration() {
        let mut src = ReplaySource::from_frames(vec![frame(0), frame(100_000), frame(200_000)]);
        assert_eq!(src.duration(), Some(200_000));
        assert_eq!(src.position(), Some(0));
        src.poll(1_000_000, &mut Vec::new());
        src.poll(1_050_000, &mut Vec::new());
        assert_eq!(
            src.position(),
            Some(50_000),
            "the cursor advances through silence; no frame was due yet"
        );
    }

    /// A wall-time lap may run far past a play-to target; the poll limit
    /// must hold the later frames back.
    #[test]
    fn a_poll_limit_holds_frames_past_the_target() {
        let mut src = ReplaySource::from_frames(vec![frame(0), frame(100_000), frame(200_000)]);
        src.set_poll_limit(Some(100_000));
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out); // anchors the clock, delivers t=0
        out.clear();
        src.poll(11_000_000, &mut out); // 10 s lap, limit holds at 100 ms
        assert_eq!(out.len(), 1, "100 ms only; 200 ms is held back");
        assert_eq!(out[0].t_us, 100_000);
        assert!(!src.is_done());

        src.set_poll_limit(None);
        out.clear();
        src.poll(11_100_000, &mut out);
        assert_eq!(out.len(), 1, "releasing the limit delivers the rest");
        assert!(src.is_done());
    }

    /// A delayed lap can ask for more log time than the play-for target
    /// allows. The pacing clock and cursor must stop on the target, not one
    /// lap past it; the reader may only deliver frames inside the window.
    #[test]
    fn a_poll_limit_clamps_the_pacing_cursor() {
        let mut src = ReplaySource::from_frames(vec![frame(0), frame(100_000), frame(200_000)]);
        src.set_poll_limit(Some(100_000));
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out); // anchors, delivers t=0
        out.clear();
        src.poll(2_000_000, &mut out); // a one-second lap, target is 100 ms
        assert_eq!(out.len(), 1, "only the 100 ms frame is inside the window");
        assert_eq!(out[0].t_us, 100_000);
        assert_eq!(
            src.position(),
            Some(100_000),
            "the cursor stops on the target"
        );
        assert!(src.poll_limit_reached(100_000));
    }

    /// A length estimate that lags the traffic must not cap the playhead.
    /// `BlfStream` falls back to the last timestamp it has read whenever the
    /// file header states no duration -- capping a finite playhead by that
    /// estimate is how a recording's plot clock froze behind the traffic it
    /// should have been following.
    #[test]
    fn a_short_duration_estimate_never_caps_the_playhead() {
        struct Lagging;
        impl FrameStream for Lagging {
            fn peek_t(&mut self) -> Option<u64> {
                Some(10_000_000)
            }
            fn next_frame(&mut self) -> Option<CanFrame> {
                None
            }
            fn duration_us(&self) -> Option<u64> {
                Some(0)
            }
        }
        let mut src = ReplaySource::new(Box::new(Lagging));
        let mut out = Vec::new();
        // The first poll only anchors the clock; the second is the one that
        // advances three seconds of playback.
        src.poll(0, &mut out);
        src.poll(3_000_000, &mut out);
        assert_eq!(
            src.position(),
            Some(3_000_000),
            "three seconds of playback reports three seconds"
        );
    }

    #[test]
    fn as_fast_as_possible_reports_the_log_end() {
        // Fast is a mode: it drains in budgeted batches and parks the cursor
        // on the log end instead of using an infinite clock.
        let mut src = ReplaySource::from_frames(vec![frame(0), frame(100_000), frame(200_000)]);
        src.set_speed(1.0, true);
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        assert_eq!(out.len(), 3, "one lap drains the whole log");
        assert_eq!(
            src.position(),
            Some(200_000),
            "the cursor parks on the log end"
        );
    }

    #[test]
    fn is_done_latches_after_stream_eof() {
        let mut src = ReplaySource::from_frames(vec![frame(0), frame(10)]);
        assert!(!src.is_done(), "not done before the first poll");
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        src.poll(1_000_000 + 100_000, &mut out);
        assert!(src.is_done(), "polling past the last frame marks done");
        let before = out.len();
        src.poll(1_000_000 + 200_000, &mut out);
        assert_eq!(out.len(), before, "done source emits nothing more");
    }

    #[test]
    fn empty_stream_becomes_done_on_first_poll() {
        let mut src = ReplaySource::from_frames(Vec::new());
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        assert!(out.is_empty());
        assert!(src.is_done(), "a stream with no frames reports done");
    }

    #[test]
    fn poll_respects_max_frames_cap() {
        // Build a stream of MAX_POLL_FRAMES + 100 frames at t=0.. so every
        // frame is due in one poll; only the cap fires.
        let frames: Vec<CanFrame> = (0..(MAX_POLL_FRAMES + 100) as u64).map(frame).collect();
        let mut src = ReplaySource::from_frames(frames);
        let mut out = Vec::new();
        // Advance the virtual clock far enough to include every frame.
        src.poll(1_000_000, &mut out);
        src.poll(1_000_000 + 10_000_000, &mut out);
        assert_eq!(
            out.len(),
            MAX_POLL_FRAMES,
            "single poll caps at MAX_POLL_FRAMES"
        );
        assert!(!src.is_done(), "capped poll must not mark the stream done");
    }

    #[test]
    fn next_deadline_tracks_the_next_frame_in_log_time() {
        let mut src = ReplaySource::from_frames(vec![frame(0), frame(100_000), frame(200_000)]);
        // Never polled: the anchor is "now", and the t=0 frame is due now.
        assert_eq!(src.next_deadline(0), Some(0));
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        // The 100 ms frame is due 100 ms after the poll that re-anchored.
        assert_eq!(src.next_deadline(1_000_000), Some(1_100_000));
    }

    #[test]
    fn next_deadline_scales_with_speed() {
        let mut src = ReplaySource::from_frames(vec![frame(0), frame(100_000)]);
        src.set_speed(2.0, false);
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        // 100 ms of log time at 2x: half the wall wait.
        assert_eq!(src.next_deadline(1_000_000), Some(1_050_000));
    }

    #[test]
    fn next_deadline_is_none_after_eof() {
        let mut src = ReplaySource::from_frames(vec![frame(0)]);
        let mut out = Vec::new();
        src.poll(1_000_000, &mut out);
        src.poll(2_000_000, &mut out);
        assert_eq!(src.next_deadline(2_000_000), None);
    }

    #[test]
    fn a_flexray_only_replay_runs_its_full_length() {
        // A pure-FlexRay log carries no CAN frames, so the CAN side is at EOF
        // from the first poll. `done` must wait for the FlexRay rows to drain,
        // or a FlexRay replay stops after one frame.
        use crate::trace::FrRow;
        let fr = |t_us: u64| FrRow {
            bus: 0,
            t_us,
            ab: 0,
            slot: 1,
            cycle: 0,
            payload: Vec::new(),
            header_crc: 0,
            flags: 0,
            name: None,
        };
        let stream = VecStream::with_fr(Vec::new(), vec![fr(0), fr(100_000), fr(200_000)]);
        let mut src = ReplaySource::new(Box::new(stream));
        let mut fr_out = Vec::new();
        // Drive the clock to and past the last row: `poll` paces, `poll_fr`
        // drains, exactly as `step` pairs them each lap.
        src.poll(0, &mut Vec::new());
        src.poll_fr(0, &mut fr_out);
        src.poll(300_000, &mut Vec::new());
        src.poll_fr(300_000, &mut fr_out);
        assert_eq!(fr_out.len(), 3, "all three FlexRay rows emit over the run");
        src.poll(400_000, &mut Vec::new());
        assert!(src.is_done(), "an exhausted FlexRay stream reports done");
    }
}
