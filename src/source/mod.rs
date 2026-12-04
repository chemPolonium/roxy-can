pub mod replay;
pub mod virtual_source;

use crate::can::frame::CanFrame;

/// Sequential iterator over decoded log frames. Unlike `FrameSource` this
/// has no clock — `ReplaySource` owns the pacing and pulls one frame at a
/// time via `peek_t`/`next_frame`. Keeping the split lets big files stream
/// straight out of an mmap without ever materializing a `Vec<CanFrame>`.
/// Sequential iterator over decoded log frames. Unlike `FrameSource` this
/// has no clock — `ReplaySource` owns the pacing and pulls one frame at a
/// time via `peek_t`/`next_frame`. Keeping the split lets big files stream
/// straight out of an mmap without ever materializing a `Vec<CanFrame>`.
/// `Send` for the same reason as `FrameSource`: the core moves threads.
pub trait FrameStream: Send {
    /// Timestamp of the next frame without consuming it; `None` at EOF.
    /// Implementations may decompress a chunk to service this call.
    fn peek_t(&mut self) -> Option<u64>;

    /// Consumes the frame `peek_t` returned.
    fn next_frame(&mut self) -> Option<CanFrame>;

    /// Total length of the log timeline in microseconds, relative to the
    /// same zero point the frames use.
    fn duration_us(&self) -> Option<u64> {
        None
    }

    /// One-line summary for the status bar (e.g. `"BLF4, 41.2 s, 312 blocks"`).
    fn describe(&self) -> String {
        String::new()
    }

    /// Drains FlexRay rows the underlying container carried alongside its
    /// CAN traffic (BLF FR_RCVMESSAGE objects, ASC `Fr RMSG` lines),
    /// delivering only rows stamped `t_us <= upto` -- the replay clock
    /// paces them like the CAN side. Containers without FR events
    /// deliver nothing.
    fn poll_fr_rows(&mut self, _upto_t_us: u64, _out: &mut Vec<crate::trace::FrRow>) {}

    /// Timestamp of the next undelivered FlexRay row without consuming
    /// it; `None` when none is queued (or the container has none). May
    /// read ahead, queuing CAN frames the same way `next_frame` would.
    fn peek_fr_t(&mut self) -> Option<u64> {
        None
    }

    /// Drains Ethernet frames the underlying container carried. Like the
    /// FlexRay rows, they are paced by the replay clock.
    fn poll_eth_frames(&mut self, _upto_t_us: u64, _out: &mut Vec<crate::eth::EthFrame>) {}

    /// Timestamp of the next undelivered Ethernet frame without consuming it.
    fn peek_eth_t(&mut self) -> Option<u64> {
        None
    }
}

/// One bus input. `Send` because the core runs on its own thread and
/// sources move with it; sources are plain data.
pub trait FrameSource: Send {
    fn poll(&mut self, now_us: u64, out: &mut Vec<CanFrame>);

    /// Called once after the CAN, FlexRay and Ethernet polls of a step, before
    /// the replay stop check. A replay source uses it to rebase its pacing
    /// clock on delivered data when the per-step budget cut the window short;
    /// other sources have no clock to settle.
    fn end_step(&mut self, _now_us: u64) {}

    fn is_done(&self) -> bool {
        false
    }

    /// Advances the source's internal clock by `us`, used to skip over
    /// time spent paused so playback resumes where it stopped.
    fn shift_time(&mut self, _us: u64) {}

    /// Playback speed multiplier (1.0 = real time); only sources with a
    /// replay clock honor this.
    fn set_speed(&mut self, _speed: f64) {}

    /// Move a replay's playhead forward by `us` of log time. The next
    /// `poll` delivers the frames that became due. Forward-only on
    /// purpose: the observers and aggregates are rebuilt by the normal
    /// step, not by a second seek path.
    fn step_forward(&mut self, _us: u64) {}

    /// Stop delivering frames past this absolute log time, even when the
    /// playhead (an as-fast-as-possible burst) is already beyond it. Used
    /// by Play-to so the target frame is the last one ingested.
    fn set_poll_limit(&mut self, _limit: Option<u64>) {}

    /// True once every frame at or before `target` has been delivered, so a
    /// pending timed play can pause. A source that only reports where its
    /// clock sits can answer this directly; a burst source whose clock jumps
    /// past the limit must check what it actually handed over.
    fn poll_limit_reached(&self, target: u64) -> bool {
        self.clock_position().is_some_and(|pos| pos >= target)
    }

    /// Current position on the source's clock, in microseconds.
    fn position(&self) -> Option<u64> {
        None
    }

    /// Internal timeline for forward-only targets. Display may follow the
    /// last delivered frame, but Play-to must advance between sparse frames.
    fn clock_position(&self) -> Option<u64> {
        self.position()
    }

    /// Total length of the source's timeline, in microseconds.
    fn duration(&self) -> Option<u64> {
        None
    }

    /// Wall-clock instant (same clock as `poll`'s `now_us`) at which this
    /// source's next frame becomes due. `None` means nothing scheduled --
    /// the event loop may sleep until a command arrives. Sources with no
    /// timeline of their own are never due.
    fn next_deadline(&self, _now_us: u64) -> Option<u64> {
        None
    }

    /// FlexRay rows from a source that carries them (a BLF replay with
    /// FR_RCVMESSAGE objects); delivered already paced like the CAN side.
    /// The default source has none.
    fn poll_fr(&mut self, _now_us: u64, _out: &mut Vec<crate::trace::FrRow>) {}

    /// Ethernet frames from a source that carries them; already paced.
    fn poll_eth(&mut self, _now_us: u64, _out: &mut Vec<crate::eth::EthFrame>) {}
}
