//! CCP calibration core hooks: receive replies and transmit CRO frames
//! through the shared CAN session/hardware path.

use super::*;

impl BusCore {
    pub(super) fn feed_calibration(&mut self, frame: &CanFrame) {
        if frame.id == self.calibration.dto_id() {
            let now = self.sim_t_us;
            self.calibration.on_can_frame(frame, now);
        }
    }

    /// Advance the CCP state machine once per step: timeouts/retries and
    /// queued requests become CRO frames on the bus (and live wire).
    pub(super) fn poll_calibration(&mut self, sim_us: u64) {
        if !self.measuring || self.trace_paused {
            return;
        }
        let frames = self.calibration.poll(sim_us);
        for frame in frames {
            self.hw.write_if_live(frame.channel, &frame);
            self.pending.push(frame.t_us, kernel::BusFrame::Can(frame));
        }
    }
}
