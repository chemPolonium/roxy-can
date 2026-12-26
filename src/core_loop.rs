//! The core side of the bus: what runs next to the bus, on the bus's own
//! thread. [`CoreLoop`] owns the core plus its two pipes (the command inbox
//! and the snapshot mailbox) and knows how to run one lap of work;
//! [`spawn_lane`] is the real thread that waits on the next deadline and
//! laps. Tests and the headless CLI run the same laps by hand instead.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bus::{BusCommand, BusCore, SnapshotMailbox};

/// How often Analyze progress is polled while a background scan is active.
const SCAN_POLL_US: u64 = 20_000;
/// Presentation cadence on a quiet running bus: the clock/playhead in the
/// snapshot still advances, without stepping at the old idle poll cadence.
const PRESENT_EVERY: Duration = Duration::from_millis(100);
/// At most one snapshot per this interval on the fast RX path.
const SNAPSHOT_EVERY: Duration = Duration::from_millis(10);
/// Fast replay presents one snapshot per ~16 ms: the core thread keeps
/// draining, while the GUI is woken at roughly 60 FPS.
const FAST_PUBLISH_EVERY: Duration = Duration::from_millis(16);

/// A thread-safe wake/repaint hook installed by the GUI host after the core
/// thread has started. The core never depends on a UI library; it only calls
/// this callback when it has news the GUI should paint promptly (command
/// results, status lines, or one Fast-replay presentation frame).
type WakeCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Default)]
pub(crate) struct WakeSignal {
    callback: Arc<Mutex<Option<WakeCallback>>>,
}

impl WakeSignal {
    pub(crate) fn set(&self, callback: WakeCallback) {
        if let Ok(mut slot) = self.callback.lock() {
            *slot = Some(callback);
        }
    }

    pub(crate) fn wake(&self) {
        let callback = self
            .callback
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(Arc::clone));
        if let Some(callback) = callback {
            callback();
        }
    }
}

/// Windows resolves condvar waits (and sleeps) on the system timer
/// interrupt, 15.625 ms apart by default -- every `recv_timeout` here
/// would overshoot its target by up to one such tick, and a 10 ms cyclic
/// timer would fire every ~15.6 ms. `timeBeginPeriod(1)` is the OS's own
/// switch for 1 ms wait resolution (per-process since Windows 10 2004);
/// the guard holds it for the thread's lifetime and restores on drop.
#[cfg(windows)]
struct WaitResolution;

#[cfg(windows)]
impl WaitResolution {
    fn raise() -> Self {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(ms: u32) -> u32;
        }
        // TIMERR_NOERROR == 0; a failure only means coarser wakes.
        unsafe { timeBeginPeriod(1) };
        Self
    }
}

#[cfg(windows)]
impl Drop for WaitResolution {
    fn drop(&mut self) {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeEndPeriod(ms: u32) -> u32;
        }
        unsafe { timeEndPeriod(1) };
    }
}

/// The UI's continuously-tuned stepping policy, handed to the core
/// thread through atomics rather than commands: these are knobs, not
/// events -- the UI writes them every frame, the core reads them
/// every lap, and a command per drag-frame would flood the inbox.
#[derive(Default)]
pub struct BusKnobs {
    stride_us: std::sync::atomic::AtomicU64,
    tol_pct: std::sync::atomic::AtomicU64,
    grace: std::sync::atomic::AtomicU64,
}

impl BusKnobs {
    pub(crate) fn set(&self, stride_us: u64, tol_pct: u64, grace: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        self.stride_us.store(stride_us, Relaxed);
        self.tol_pct.store(tol_pct, Relaxed);
        self.grace.store(grace, Relaxed);
    }

    pub(crate) fn stride_us(&self) -> u64 {
        self.stride_us.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn tol_pct(&self) -> u64 {
        self.tol_pct.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn grace(&self) -> u64 {
        self.grace.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// The core as a runnable unit: bus state plus the receiving end of both
/// pipes. Manual drives keep one on the UI thread; the threaded drive
/// hands one to [`spawn_lane`].
pub(crate) struct CoreLoop {
    pub(crate) core: BusCore,
    inbox: Receiver<BusCommand>,
    mail: SnapshotMailbox,
    /// Status text from applied commands, riding the next publish.
    pending_status: Option<String>,
    wake: WakeSignal,
    /// Cached exact decode context shared with each published snapshot.
    /// Rebuilt only after commands or DBC reloads change the model.
    exact_context: Option<Arc<crate::exact::ExactContext>>,
    exact_dirty: bool,
}

impl CoreLoop {
    pub(crate) fn new(core: BusCore, inbox: Receiver<BusCommand>, mail: SnapshotMailbox) -> Self {
        CoreLoop {
            core,
            inbox,
            mail,
            pending_status: None,
            wake: WakeSignal::default(),
            exact_context: None,
            exact_dirty: true,
        }
    }

    pub(crate) fn wake_signal(&self) -> WakeSignal {
        self.wake.clone()
    }

    /// Puts one news line on the bar *and* in the Write ring. The bar shows a
    /// single message and the next one erases it, so anything the user may need
    /// to find again -- a trigger that fired, a replay that finished, a load
    /// that half-worked -- has to be recorded as it is announced.
    fn note(&mut self, kind: crate::bus::WriteKind, text: String) {
        if text.is_empty() {
            return;
        }
        self.core.write_push(kind, text.clone());
        self.pending_status = Some(text);
    }

    /// Applies one command; `true` when it restarted the run's clock
    /// (the threaded lap re-anchors its wall-clock zero on that).
    fn apply(&mut self, cmd: BusCommand) -> bool {
        let clock_reset = matches!(cmd, BusCommand::StartVirtual);
        let mut status = String::new();
        self.core.handle(cmd, &mut status);
        self.note(crate::bus::WriteKind::Info, status);
        self.exact_dirty = true;
        clock_reset
    }

    /// Applies every queued command. Reports whether anything ran and
    /// whether the run clock restarted.
    pub(crate) fn drain(&mut self) -> (bool, bool) {
        let mut any = false;
        let mut clock_reset = false;
        while let Ok(cmd) = self.inbox.try_recv() {
            clock_reset |= self.apply(cmd);
            any = true;
        }
        (any, clock_reset)
    }

    /// Publishes the current frame into the mailbox; pending status rides
    /// along once and clears. Status is news, not state.
    pub(crate) fn publish(&mut self) {
        self.core.publish_loads();
        self.core.publish_nodes();
        self.core.publish_write();
        self.core.publish_trace();
        if self.exact_dirty || self.exact_context.is_none() {
            self.exact_context = Some(Arc::new(crate::exact::ExactContext::capture(&self.core)));
            self.exact_dirty = false;
        }
        let status = self.pending_status.take();
        let mut snap = self.core.snapshot_with_status(status);
        snap.exact_context = self.exact_context.clone();
        let snap = Arc::new(snap);
        *self.mail.lock().expect("snapshot mailbox poisoned") = snap;
    }

    /// One hand-cranked lap, exactly what the UI loop's `tick` always
    /// meant: drain, step the bus to `now_us`, publish. No gating -- the
    /// caller decides whether this lap should step at all.
    pub(crate) fn step_lap(&mut self, now_us: u64, stride: u64, tol_pct: u64, grace: u64) {
        self.drain();
        let mut status = String::new();
        self.core.step(now_us, stride, tol_pct, grace, &mut status);
        // News from inside a step -- a trigger firing, a post-roll ending, a
        // replay finishing -- is what the bar loses on the next frame.
        self.note(crate::bus::WriteKind::Info, status);
        self.publish();
    }
}

/// The core thread: wait for the next command or bus deadline, lap,
/// publish. Exits when every sender is gone (the UI dropped). The
/// clock is the thread's own -- a fresh run (`StartVirtual`) re-anchors
/// it, which is what keeps sim time and wall time in step.
///
/// Sleep is deadline-driven: with no measurement, scan or DBC sweep pending
/// the thread blocks on the command inbox instead of polling; a quiet
/// running bus wakes only for its next scheduled event (or the slow
/// presentation cadence that keeps the snapshot clock live).
pub(crate) fn spawn_lane(mut lane: CoreLoop, knobs: Arc<BusKnobs>) {
    let _ = std::thread::Builder::new()
        .name("bus-core".to_string())
        .spawn(move || {
            // Deadline waits only mean something at 1 ms resolution (see
            // `WaitResolution`); held until the thread exits.
            #[cfg(windows)]
            let _wait_resolution = WaitResolution::raise();
            let mut clock_zero = Instant::now();
            // Rate limit for the DBC auto-reload sweep: cheap stats, but
            // there is no reason to stat attached files every lap.
            let mut last_dbc_sweep = Instant::now();
            let mut last_publish = Instant::now() - SNAPSHOT_EVERY;
            loop {
                let now = elapsed_us(clock_zero);
                let mut wake_ui = false;
                // The Analyze scan runs off-thread even while the bus is
                // stopped; publish its result without waiting for a step.
                if lane.core.poll_replay_scan() {
                    lane.publish();
                    wake_ui = true;
                }
                let fast_replay = lane.core.fast_replay_active();
                let fast_rx =
                    lane.core.measuring && !lane.core.trace_paused && lane.core.wants_fast_rx();
                // Earliest wall instant with work for this thread. `None`
                // means nothing is scheduled and only a command can wake us.
                let mut wake: Option<u64> = None;
                let mut note = |at: u64| {
                    wake = Some(wake.map_or(at, |cur| cur.min(at)));
                };
                if let Some(deadline) = lane.core.next_deadline(now) {
                    note(deadline);
                }
                if lane.core.replay_scan_active() {
                    note(now.saturating_add(SCAN_POLL_US));
                }
                let sweep_left = Duration::from_secs(2).saturating_sub(last_dbc_sweep.elapsed());
                note(now.saturating_add(sweep_left.as_micros() as u64));
                if lane.core.measuring && !lane.core.trace_paused {
                    let present_left = PRESENT_EVERY.saturating_sub(last_publish.elapsed());
                    note(now.saturating_add(present_left.as_micros() as u64));
                }
                let received = match wake {
                    Some(at) => {
                        match lane
                            .inbox
                            .recv_timeout(Duration::from_micros(at.saturating_sub(now)))
                        {
                            Ok(cmd) => Some(cmd),
                            Err(RecvTimeoutError::Timeout) => None,
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    // Truly idle: block until the UI sends a command.
                    None => match lane.inbox.recv() {
                        Ok(cmd) => Some(cmd),
                        Err(_) => break,
                    },
                };
                let (mut any, mut clock_reset) = (false, false);
                if let Some(cmd) = received {
                    any = true;
                    let (reset, panicked) =
                        catch_core_panic("command handling", || lane.apply(cmd));
                    if panicked {
                        lane.halt_after_internal_error("command handling");
                    } else if let Some(reset) = reset {
                        clock_reset = reset;
                    }
                    let (drained, panicked) =
                        catch_core_panic("command queue drain", || lane.drain());
                    if panicked {
                        lane.halt_after_internal_error("command queue drain");
                    } else if let Some((more, more_reset)) = drained {
                        clock_reset |= more_reset;
                        any |= more;
                    }
                }
                if any {
                    wake_ui = true;
                }
                if clock_reset {
                    // The run restarted: sim time zeroed by the command,
                    // wall anchor re-set here, in the same stroke.
                    clock_zero = Instant::now();
                }
                // External DBC edits flow back in without a manual reload:
                // checksums are cheap, the sweep runs at most every 2 s.
                if last_dbc_sweep.elapsed() >= Duration::from_secs(2) {
                    last_dbc_sweep = Instant::now();
                    if let Some(status) = lane.core.maybe_reload_changed_dbcs() {
                        lane.note(crate::bus::WriteKind::Info, status);
                        any = true;
                        lane.exact_dirty = true;
                    }
                }
                let fast_replay = fast_replay || lane.core.fast_replay_active();
                if lane.core.measuring && !lane.core.trace_paused {
                    let now = elapsed_us(clock_zero);
                    let mut status = String::new();
                    let (_, panicked) = catch_core_panic("measurement step", || {
                        lane.core.step_to(
                            now,
                            knobs.stride_us(),
                            knobs.tol_pct(),
                            knobs.grace(),
                            &mut status,
                        );
                    });
                    if panicked {
                        lane.halt_after_internal_error("measurement step");
                    }
                    let had_status = !status.is_empty();
                    lane.note(crate::bus::WriteKind::Info, status);
                    if panicked || had_status {
                        wake_ui = true;
                    }
                    // Fast RX laps are cheap; full snapshots are not. Keep the
                    // mailbox fresh at 100 Hz instead of 1000 Hz. Fast replay
                    // keeps draining on the core thread but only presents a
                    // snapshot/wake to the GUI at ~60 FPS.
                    let publish_interval = if fast_replay {
                        FAST_PUBLISH_EVERY
                    } else if fast_rx {
                        SNAPSHOT_EVERY
                    } else {
                        Duration::ZERO
                    };
                    if panicked
                        || had_status
                        || publish_interval.is_zero()
                        || last_publish.elapsed() >= publish_interval
                    {
                        lane.publish();
                        last_publish = Instant::now();
                        if fast_replay {
                            wake_ui = true;
                        }
                    }
                } else if lane.core.measuring {
                    if !lane.core.pace.paused() {
                        lane.core.pace.note_pause(elapsed_us(clock_zero));
                    }
                    if any {
                        lane.publish();
                        last_publish = Instant::now();
                    }
                } else if any {
                    // A stopped bus still owes the UI its answers:
                    // command results ride the next published snapshot.
                    lane.publish();
                    last_publish = Instant::now();
                }
                if wake_ui || any {
                    lane.wake.wake();
                }
            }
        });
}

fn elapsed_us(since: Instant) -> u64 {
    since.elapsed().as_micros() as u64
}

/// Runs `f` behind `catch_unwind`: a bug in the core (never scripts --
/// those carry their own budget and fuse) is caught here instead of
/// silently killing the "bus-core" thread. The caller turns the second
/// element into a halt via [`CoreLoop::halt_after_internal_error`].
fn catch_core_panic<T>(what: &'static str, f: impl FnOnce() -> T) -> (Option<T>, bool) {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => (Some(v), false),
        Err(_) => {
            eprintln!("roxy-can core: panicked during {what}");
            (None, true)
        }
    }
}

impl CoreLoop {
    /// The panic path: a loud error on the Write/status surfaces, the
    /// measurement stops, and the recording is closed -- the loop keeps
    /// servicing commands and idles rather than hot-looping on the
    /// state that tripped it.
    fn halt_after_internal_error(&mut self, what: &str) {
        self.note(
            crate::bus::WriteKind::Error,
            format!("[core] internal error (panic): {what} -- measurement stopped; save your work and report the reproduction steps"),
        );
        self.core.measuring = false;
        self.core.in_step = false;
        self.core.recorder.close();
        self.core.recorder.recording = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A panicking lap halts the core loudly: measuring stops, the status
    /// names the panic, and the halt is reachable from the loop's own
    /// catch site.
    #[test]
    fn a_panicking_lap_halts_instead_of_killing_the_thread() {
        let (_tx, rx) = std::sync::mpsc::channel();
        let core = crate::bus::BusCore::new(vec![]);
        let mut lane = CoreLoop::new(core, rx, crate::bus::new_mailbox());
        lane.core.measuring = true;

        let (_, panicked) = catch_core_panic("测试", || panic!("injected"));
        assert!(panicked);
        lane.halt_after_internal_error("测试");

        assert!(!lane.core.measuring, "the measurement stops");
        let status = lane.pending_status.clone().expect("a status line");
        assert!(
            status.contains("panic") && status.contains("测试"),
            "the status names the fault site: {status}"
        );
    }
}
