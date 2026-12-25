//! Observer-window models and the analysis-window registry.

use std::collections::{HashMap, HashSet};

/// Which buses/messages an analysis window looks at. The three bus numbering
/// spaces are separate variants on purpose: `Bus` is a CAN channel index,
/// `FrBus` a FlexRay cluster index (the number the tables print as
/// `FR{n}`), `EthBus` an Ethernet bus index (`ETH{n}`) -- the same integer
/// means a different cable in each.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SigScope {
    All,
    Bus(u8),
    /// One FlexRay cluster: its rows only, no CAN rows.
    FrBus(u8),
    /// One Ethernet bus: its rows only, no CAN or FlexRay rows.
    EthBus(u8),
    Manual,
}

/// What one analysis window's hand-picked selection set can name.
///
/// A type rather than the `(bus, index)` tuple it grew out of because the
/// numbering spaces overlap on arbitrary integers: `(0, 5)` is both CAN channel
/// 0 with id 5 *and* FlexRay cluster 0 with slot 5. One tuple-keyed set would
/// let a CAN pick admit a FlexRay row and vice versa; naming the bus kind in the
/// element makes that impossible, and it also says which of them a CAN channel
/// being added or removed may renumber (only `Can` -- a cluster index is not a
/// channel index). An Ethernet row is identified by its L2 flow, the same key
/// its Messages/Statistics tally uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Pick {
    Can { ch: u8, id: u32 },
    Fr { bus: u8, slot: u16 },
    Eth(crate::aggregate::EthFlowKey),
}

/// Which analysis window the Filter Selection popup edits.
#[derive(Clone, Copy, PartialEq)]
pub enum PopupTarget {
    Graphics(usize),
    Values(usize),
    State(usize),
}

#[derive(Clone)]
pub struct TraceWin {
    /// Stable instance id; survives saves and slot assignments.
    pub id: u32,
    pub name: String,
    pub opened: bool,
    pub scope: SigScope,
    pub manual: HashSet<Pick>,
    pub filter: String,
    pub dir: usize,
    pub dbc_only: bool,
    /// Payload byte search: hex pairs, spaces optional (`11 22 3F` or
    /// `11223f`). Rows whose payload contains the sequence match.
    pub payload: String,
    /// Frame-kind filter: 0 any / 1 classic data / 2 FD / 3 RTR / 4 error.
    pub flags_kind: usize,
    /// Time-range filter text (seconds): blank = no bound. Parsed to f64
    /// at match time; invalid text is ignored.
    pub time_from: String,
    pub time_to: String,
    /// Whether the extra filter row (payload / kind / DBC only / time
    /// range) is expanded. Session state; starts collapsed so the main
    /// toolbar stays short.
    pub filters_open: bool,
    /// Whether FlexRay rows expand into decoded signal child rows (needs
    /// the arriving row's own cluster description). Session state.
    pub fr_expand: bool,
}

#[derive(Clone)]
pub struct MsgWin {
    /// Stable instance id; survives saves and slot assignments.
    pub id: u32,
    pub name: String,
    pub opened: bool,
    pub scope: SigScope,
    pub manual: HashSet<Pick>,
    pub filter: String,
    pub dbc_only: bool,
    /// Text-sync test fixture.
    #[cfg(test)]
    pub(crate) text_keys: Vec<(u8, u32)>,
    #[cfg(test)]
    pub(crate) text_header: String,
    #[cfg(test)]
    pub(crate) text_rows: Vec<crate::app::MsgRowText>,
}

#[derive(Clone)]
pub struct StatsWin {
    pub name: String,
    pub opened: bool,
    pub scope: SigScope,
    pub manual: HashSet<Pick>,
    /// Text-sync test fixture.
    #[cfg(test)]
    pub(crate) text_keys: Vec<(u8, u32)>,
    #[cfg(test)]
    pub(crate) text_header: String,
    #[cfg(test)]
    pub(crate) text_rows: Vec<crate::app::StatsRowText>,
}

use crate::app::App;
use crate::observe::{GfxSignal, GraphicsWindow, ValueRow, ValuesWindow};

/// Multi-instance observer windows the Measurement Setup Pages manager can
/// rename, delete or list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObserverWindowKind {
    Trace,
    Messages,
    Graphic,
    Values,
    State,
}

impl ObserverWindowKind {
    pub fn label(self) -> &'static str {
        match self {
            ObserverWindowKind::Trace => "Trace",
            ObserverWindowKind::Messages => "Messages",
            ObserverWindowKind::Graphic => "Graphic",
            ObserverWindowKind::Values => "Values",
            ObserverWindowKind::State => "State",
        }
    }
}

impl App {
    /// Renames one multi-instance observer window; blank names are refused so
    /// a panel cannot turn into an unlabelled row in the Pages tree.
    pub fn rename_observer_window(
        &mut self,
        kind: ObserverWindowKind,
        id: u32,
        name: &str,
    ) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let slot = match kind {
            ObserverWindowKind::Trace => self
                .trace_windows
                .iter_mut()
                .find(|window| window.id == id)
                .map(|window| &mut window.name),
            ObserverWindowKind::Messages => self
                .msg_windows
                .iter_mut()
                .find(|window| window.id == id)
                .map(|window| &mut window.name),
            ObserverWindowKind::Graphic => self
                .graphics
                .iter_mut()
                .find(|window| window.id == id)
                .map(|window| &mut window.name),
            ObserverWindowKind::Values => self
                .values_windows
                .iter_mut()
                .find(|window| window.id == id)
                .map(|window| &mut window.name),
            ObserverWindowKind::State => self
                .state_trackers
                .iter_mut()
                .find(|window| window.id == id)
                .map(|window| &mut window.name),
        };
        let Some(target) = slot else {
            return false;
        };
        *target = trimmed.to_string();
        true
    }

    /// Deletes one multi-instance observer window. Every kind keeps at least
    /// one instance so the slot menus and layout defaults never point at a
    /// missing observer; subscriptions only used by the deleted window are
    /// pruned through the normal command path.
    pub fn remove_observer_window(
        &mut self,
        kind: ObserverWindowKind,
        id: u32,
    ) -> Result<(), String> {
        let label = kind.label();
        let keep_one = || format!("keep at least one {label} panel");
        match kind {
            ObserverWindowKind::Trace => {
                let Some(pos) = self.trace_windows.iter().position(|w| w.id == id) else {
                    return Err(format!("{label} panel not found"));
                };
                if self.trace_windows.len() <= 1 {
                    return Err(keep_one());
                }
                self.trace_windows.remove(pos);
            }
            ObserverWindowKind::Messages => {
                let Some(pos) = self.msg_windows.iter().position(|w| w.id == id) else {
                    return Err(format!("{label} panel not found"));
                };
                if self.msg_windows.len() <= 1 {
                    return Err(keep_one());
                }
                self.msg_windows.remove(pos);
            }
            ObserverWindowKind::Graphic => {
                let Some(pos) = self.graphics.iter().position(|w| w.id == id) else {
                    return Err(format!("{label} panel not found"));
                };
                if self.graphics.len() <= 1 {
                    return Err(keep_one());
                }
                let removed = self.graphics.remove(pos);
                for key in removed.signals.into_iter().map(|signal| signal.key) {
                    self.prune_signal(&key);
                }
            }
            ObserverWindowKind::Values => {
                let Some(pos) = self.values_windows.iter().position(|w| w.id == id) else {
                    return Err(format!("{label} panel not found"));
                };
                if self.values_windows.len() <= 1 {
                    return Err(keep_one());
                }
                let removed = self.values_windows.remove(pos);
                for key in removed.rows.into_iter().map(|row| row.key) {
                    self.prune_signal(&key);
                }
            }
            ObserverWindowKind::State => {
                let Some(pos) = self.state_trackers.iter().position(|w| w.id == id) else {
                    return Err(format!("{label} panel not found"));
                };
                if self.state_trackers.len() <= 1 {
                    return Err(keep_one());
                }
                let removed = self.state_trackers.remove(pos);
                for key in removed.signals.into_iter().map(|signal| signal.key) {
                    self.prune_signal(&key);
                }
            }
        }
        Ok(())
    }
    /// Adds or removes a signal in a Graphics/Values/State window's list
    /// (used by the Signal Selection popup).
    pub fn set_win_signal(&mut self, target: PopupTarget, key: crate::observe::SigKey, on: bool) {
        if let PopupTarget::Values(i) = target {
            let Some(window) = self.values_windows.get_mut(i) else {
                return;
            };
            if on {
                if window.rows.iter().any(|row| row.key == key) {
                    return;
                }
                window.rows.push(ValueRow {
                    key: key.clone(),
                    label: key.name().to_string(),
                    ..Default::default()
                });
                self.subscribe(key);
            } else {
                window.rows.retain(|row| row.key != key);
                self.prune_signal(&key);
            }
            return;
        }
        let signals: Option<&mut Vec<GfxSignal>> = match target {
            PopupTarget::Graphics(i) => self.graphics.get_mut(i).map(|w| &mut w.signals),
            PopupTarget::State(i) => self.state_trackers.get_mut(i).map(|w| &mut w.signals),
            PopupTarget::Values(_) => None,
        };
        let Some(signals) = signals else {
            return;
        };
        let present = signals.iter().any(|s| s.key == key);
        if on == present {
            return;
        }
        if on {
            signals.push(GfxSignal {
                key: key.clone(),
                plot: true,
                y_mode: crate::observe::YMode::Auto,
            });
        } else {
            signals.retain(|s| s.key != key);
            // Session color memory and per-signal state state of a removed
            // State Tracker row are dead weight; a re-added signal starts
            // fresh.
            if let PopupTarget::State(i) = target
                && let Some(w) = self.state_trackers.get_mut(i)
            {
                w.color_slots.remove(&key);
                w.rules.remove(&key);
                w.overrides.remove(&key);
            }
        }
        if on {
            self.subscribe(key);
        } else {
            self.prune_signal(&key);
        }
    }

    /// Sets one Graphic signal's Plot checkbox. Membership in the window is
    /// implicit Read; a new signal is added when toggled on from elsewhere.
    pub fn set_graphic_signal_plot(
        &mut self,
        window: usize,
        key: crate::observe::SigKey,
        plot: bool,
    ) {
        let Some(win) = self.graphics.get_mut(window) else {
            return;
        };
        if let Some(signal) = win.signals.iter_mut().find(|signal| signal.key == key) {
            signal.plot = plot;
        } else {
            win.signals.push(GfxSignal {
                key: key.clone(),
                plot,
                y_mode: crate::observe::YMode::Auto,
            });
            self.subscribe(key);
        }
    }

    /// Removes a signal from the Graphics window (moving it back left) and
    /// prunes its subscription if no other observer still references it.
    pub fn remove_graphic_signal(&mut self, window: usize, key: &crate::observe::SigKey) {
        let Some(win) = self.graphics.get_mut(window) else {
            return;
        };
        if win.signals.iter().any(|signal| &signal.key == key) {
            win.signals.retain(|signal| &signal.key != key);
            self.prune_signal(key);
        }
    }

    /// Moves a Graphic signal to another index (drag reorder / up-down).
    pub fn move_graphic_signal(
        &mut self,
        window: usize,
        key: &crate::observe::SigKey,
        to: usize,
    ) -> bool {
        let Some(win) = self.graphics.get_mut(window) else {
            return false;
        };
        let Some(from) = win.signals.iter().position(|signal| &signal.key == key) else {
            return false;
        };
        if win.signals.len() <= 1 {
            return false;
        }
        let to = to.min(win.signals.len() - 1);
        if from == to {
            return false;
        }
        let signal = win.signals.remove(from);
        win.signals.insert(to, signal);
        true
    }

    /// One or two tile columns per Values window; clamped here so project
    /// loads stay safe too.
    pub fn set_values_columns(&mut self, window: usize, columns: u8) {
        if let Some(window) = self.values_windows.get_mut(window) {
            window.columns = columns.clamp(1, 2);
        }
    }

    pub fn new_trace_window(&mut self) {
        self.trace_counter += 1;
        self.trace_windows.push(TraceWin {
            id: self.trace_counter as u32,
            name: format!("Trace {}", self.trace_counter),
            opened: true,
            scope: SigScope::All,
            manual: HashSet::new(),
            filter: String::new(),
            dir: 0,
            dbc_only: false,
            payload: String::new(),
            flags_kind: 0,
            time_from: String::new(),
            time_to: String::new(),
            filters_open: false,
            fr_expand: false,
        });
    }

    pub fn new_msg_window(&mut self) {
        self.msg_counter += 1;
        self.msg_windows.push(MsgWin {
            id: self.msg_counter as u32,
            name: format!("Messages {}", self.msg_counter),
            opened: true,
            scope: SigScope::All,
            manual: HashSet::new(),
            filter: String::new(),
            dbc_only: false,
            #[cfg(test)]
            text_keys: Vec::new(),
            #[cfg(test)]
            text_header: String::new(),
            #[cfg(test)]
            text_rows: Vec::new(),
        });
    }

    pub fn new_stats_window(&mut self) {
        self.stats_counter += 1;
        self.stats_windows.push(StatsWin {
            name: format!("Message Statistics {}", self.stats_counter),
            opened: true,
            scope: SigScope::All,
            manual: HashSet::new(),
            #[cfg(test)]
            text_keys: Vec::new(),
            #[cfg(test)]
            text_header: String::new(),
            #[cfg(test)]
            text_rows: Vec::new(),
        });
    }

    pub fn new_graphics_window(&mut self) {
        self.graphics_counter += 1;
        self.graphics.push(GraphicsWindow {
            id: self.graphics_counter as u32,
            name: format!("Graphic {}", self.graphics_counter),
            signals: Vec::new(),
            time_window_s: 10.0,
            stacked: false,
            opened: true,
            #[cfg(test)]
            t_offset_s: 0.0,
            show_cursor: true,
            zoom_enabled: false,
            show_markers: true,
            #[cfg(test)]
            y_locks: HashMap::new(),
            #[cfg(test)]
            legend_keys: Vec::new(),
            #[cfg(test)]
            legend: Vec::new(),
        });
    }

    pub fn new_values_window(&mut self) {
        self.values_counter += 1;
        self.values_windows.push(ValuesWindow {
            id: self.values_counter as u32,
            name: format!("Values {}", self.values_counter),
            rows: Vec::new(),
            columns: 1,
            opened: true,
            #[cfg(test)]
            text_keys: Vec::new(),
            #[cfg(test)]
            text_cache: Vec::new(),
        });
    }

    pub fn new_state_window(&mut self) {
        self.state_counter += 1;
        self.state_trackers.push(crate::observe::StateWin {
            id: self.state_counter as u32,
            name: format!("State {}", self.state_counter),
            opened: true,
            signals: Vec::new(),
            time_window_s: 20.0,
            min_shown_ms: 0,
            color_slots: HashMap::new(),
            rules: HashMap::new(),
            overrides: HashMap::new(),
        });
    }

    /// Scope check shared by all analysis windows: All passes everything,
    /// Bus passes one CAN channel, Manual uses that window's own selection
    /// set, the other two bus kinds pass nothing on this side of the table.
    pub fn scope_match(scope: SigScope, manual: &HashSet<Pick>, channel: u8, id: u32) -> bool {
        match scope {
            SigScope::All => true,
            SigScope::Bus(ch) => channel == ch,
            SigScope::FrBus(_) | SigScope::EthBus(_) => false,
            SigScope::Manual => manual.contains(&Pick::Can { ch: channel, id }),
        }
    }

    /// The FlexRay side of [`Self::scope_match`]: `FrBus` keeps one
    /// cluster's rows, `Bus` and `EthBus` (picks for the other cables) drop
    /// them, and `Manual` admits exactly the slots hand-picked for this
    /// window.
    pub fn scope_match_fr(scope: SigScope, manual: &HashSet<Pick>, bus: u8, slot: u16) -> bool {
        match scope {
            SigScope::All => true,
            SigScope::FrBus(b) => b == bus,
            SigScope::Bus(_) | SigScope::EthBus(_) => false,
            SigScope::Manual => manual.contains(&Pick::Fr { bus, slot }),
        }
    }

    /// The Ethernet side of the same scope: an Ethernet bus keeps its own
    /// flows, the CAN and FlexRay scopes drop them, and Manual admits exactly
    /// the flows hand-picked for this window.
    pub fn scope_match_eth(
        scope: SigScope,
        manual: &HashSet<Pick>,
        flow: &crate::aggregate::EthFlowKey,
    ) -> bool {
        match scope {
            SigScope::All => true,
            SigScope::EthBus(b) => b == flow.bus,
            SigScope::Bus(_) | SigScope::FrBus(_) => false,
            SigScope::Manual => manual.contains(&Pick::Eth(*flow)),
        }
    }

    /// The same label for a flow key, shared by rows, pickers and CSV exports
    /// so a name cannot differ between what is shown and what is written.
    pub(crate) fn eth_flow_name(&self, key: &crate::aggregate::EthFlowKey) -> String {
        let macs = format!(
            "{} > {}",
            crate::eth::db::mac_text(&key.src),
            crate::eth::db::mac_text(&key.dst)
        );
        let Some(db) = self.eth_db(key.bus) else {
            return macs;
        };
        match db.match_flow(&key.flow(), self.eth_length_includes_header) {
            crate::eth::db::EthMatch::Unique(i) => db.frames[i].name.clone(),
            crate::eth::db::EthMatch::Ambiguous(n) => format!("<{n} candidates>  {macs}"),
            crate::eth::db::EthMatch::None => macs,
        }
    }

    pub fn window_counters(&self) -> crate::config::Counters {
        crate::config::Counters {
            trace: self.trace_counter,
            msg: self.msg_counter,
            stats: self.stats_counter,
            graphics: self.graphics_counter,
            values: self.values_counter,
            // Keep the legacy field populated for older readers.
            data: self.values_counter,
            state: self.state_counter,
        }
    }

    pub fn set_window_counters(&mut self, c: crate::config::Counters) {
        self.trace_counter = c.trace.max(self.trace_windows.len()).max(
            self.trace_windows
                .iter()
                .map(|w| w.id as usize)
                .max()
                .unwrap_or(0),
        );
        self.msg_counter = c.msg.max(self.msg_windows.len()).max(
            self.msg_windows
                .iter()
                .map(|w| w.id as usize)
                .max()
                .unwrap_or(0),
        );
        self.stats_counter = c.stats.max(self.stats_windows.len());
        self.graphics_counter = c.graphics.max(self.graphics.len()).max(
            self.graphics
                .iter()
                .map(|w| w.id as usize)
                .max()
                .unwrap_or(0),
        );
        self.values_counter = c.values.max(c.data).max(self.values_windows.len()).max(
            self.values_windows
                .iter()
                .map(|w| w.id as usize)
                .max()
                .unwrap_or(0),
        );
        self.state_counter = c.state.max(self.state_trackers.len()).max(
            self.state_trackers
                .iter()
                .map(|w| w.id as usize)
                .max()
                .unwrap_or(0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observer_windows_rename_and_remove_keep_one_per_kind() {
        let mut app = App::headless();
        let trace = app.trace_windows[0].id;
        assert!(app.rename_observer_window(ObserverWindowKind::Trace, trace, "  Bus overview  "));
        assert_eq!(app.trace_windows[0].name, "Bus overview");
        assert!(!app.rename_observer_window(ObserverWindowKind::Trace, trace, "   "));

        let err = app
            .remove_observer_window(ObserverWindowKind::Trace, trace)
            .expect_err("last Trace stays");
        assert!(err.contains("keep at least one Trace panel"), "{err}");

        app.new_trace_window();
        let second = app.trace_windows[1].id;
        app.remove_observer_window(ObserverWindowKind::Trace, second)
            .expect("extra Trace can be removed");
        assert_eq!(app.trace_windows.len(), 1);
        assert_eq!(app.trace_windows[0].id, trace);

        let before = app.graphics.len();
        let gfx = app.graphics[0].id;
        app.new_graphics_window();
        assert_eq!(app.graphics.len(), before + 1);
        app.remove_observer_window(ObserverWindowKind::Graphic, gfx)
            .expect("one Graphic remains");
        assert_eq!(app.graphics.len(), before);
        assert!(app.graphics.iter().all(|window| window.id != gfx));
    }
}
