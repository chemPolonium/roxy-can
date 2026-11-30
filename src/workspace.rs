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

/// One Trace row: a CAN, FlexRay or Ethernet frame. The three share the Trace
/// window's table, interleaved by time -- CANoe's Trace shape -- while their
/// storage and the rest of each pipeline stay apart.
#[cfg(test)]
#[derive(Clone, Debug)]
pub enum TraceRow {
    Can(crate::can::frame::CanFrame),
    /// A FlexRay frame row and how many decoded signal child rows the window
    /// shows under it.
    ///
    /// The children are deliberately *not* entries of their own in the cache. A
    /// 50 000-row FlexRay ring expands into some 217 000 of them, and carrying
    /// that many 88-byte rows -- pushing them, moving the list into the cache and
    /// dropping the previous one -- was most of a rebuild
    /// ([`crate::headless_tests::perf_flexray_child_build_split`], `--release`),
    /// for a table that shows a few dozen rows at a time. The count is all the
    /// list has to remember; the draw resolves an ordinal against the frame row's
    /// own payload ([`crate::app::App::fr_child_cell`]).
    Fr(crate::trace::FrRow, u32),
    /// An Ethernet frame as captured; its decoded signals are reachable
    /// through the flow's matrix definition rather than cached as child rows.
    Eth(crate::eth::EthFrame),
}

#[cfg(test)]
impl TraceRow {
    pub fn t_us(&self) -> u64 {
        match self {
            TraceRow::Can(f) => f.t_us,
            TraceRow::Fr(r, _) => r.t_us,
            TraceRow::Eth(f) => f.t_us,
        }
    }

    /// The decoded signal child rows this row owns: one per signal of the frame
    /// it carries that its payload actually holds.
    pub fn kids(&self) -> u32 {
        match self {
            TraceRow::Can(_) | TraceRow::Eth(_) => 0,
            TraceRow::Fr(_, kids) => *kids,
        }
    }

    /// How many table rows this cache entry occupies -- itself, plus its
    /// children. The Trace table's virtual scrolling counts in these.
    pub fn span(&self) -> usize {
        1 + self.kids() as usize
    }
}

/// The table rows a whole cache list occupies: `ends[i]` is the first table row
/// *after* cache entry `i`, and the return value is the total the list covers.
/// `ends` is a buffer the caller reuses (the Trace window's scratch pad, never
/// read between draws), so a 50 000-row list costs no allocation per frame.
#[cfg(test)]
pub(crate) fn table_row_spans(
    #[cfg(test)] rows: &std::collections::VecDeque<TraceRow>,
    ends: &mut Vec<usize>,
) -> usize {
    ends.clear();
    ends.reserve(rows.len());
    let mut total = 0usize;
    for r in rows {
        total += r.span();
        ends.push(total);
    }
    total
}

/// Which cache entry table row `n` belongs to, and which part of it: offset `0`
/// is the row itself, `1..` its decoded children. `ends` is what
/// [`table_row_spans`] produced, and `n` must be inside it.
#[cfg(test)]
pub(crate) fn locate_row(ends: &[usize], n: usize) -> (usize, usize) {
    let ix = ends.partition_point(|&e| e <= n);
    (ix, n - if ix == 0 { 0 } else { ends[ix - 1] })
}

/// Which analysis window the Filter Selection popup edits.
#[derive(Clone, Copy, PartialEq)]
pub enum PopupTarget {
    Graphics(usize),
    Values(usize),
    State(usize),
}

/// A trace window's filter lens, cloned out of the window so the per-gate
/// row refresh can walk the ring without holding the window borrowed.
///
/// The text fields are stored **prepared** (uppercased, parsed) rather than as
/// raw text on purpose: the walk runs once per row, and formatting the query,
/// the payload pattern and the time bounds inside it used to allocate a String
/// per row -- 174 ns of pure bookkeeping per row, measured on a 50 000-row
/// FlexRay ring.
#[derive(Clone, PartialEq)]
pub struct TraceFilter {
    pub scope: SigScope,
    pub manual: HashSet<Pick>,
    /// The search text, trimmed and uppercased; `None` when there is nothing
    /// to search for (empty box, or a `Name>10` value condition instead).
    pub query: Option<String>,
    pub dir: usize,
    pub dbc_only: bool,
    /// The payload byte pattern, hex pairs with optional spaces (`11 22 3F`);
    /// `None` for an empty or unparseable pattern -- unparseable text is
    /// ignored rather than filtering everything away.
    pub needle: Option<Vec<u8>>,
    pub flags_kind: usize,
    /// Time-range bounds in seconds; `None` = that end unbound (blank or
    /// unparsable text).
    pub from_s: Option<f64>,
    pub to_s: Option<f64>,
    /// Signal-value conditions parsed from the filter text
    /// (`Name>10`, `Name<=5`, ...).
    pub value_conds: Vec<ValueCond>,
    /// An exact address written as `id:1ABCDEF[x]` or `slot:13`. The plain text
    /// is a *substring* search -- which is what makes it handy to type and what
    /// makes `13` match slot 113 as well. These two prefixes are how you ask
    /// for one address and nothing else, and the Trace row menu writes one.
    /// A colon rather than `=`: the box already reads `Name=3` as a signal
    /// condition, and a DBC signal really can be called `Slot` or `ID`.
    pub exact: Option<ExactAddr>,
}

/// One exact address in the filter box: a CAN id with its frame class, or a
/// FlexRay slot. The two are separate because the numbers live in different
/// spaces -- `id:13` is CAN 13, `slot:13` is cluster slot 13, and neither says
/// anything the other does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExactAddr {
    Can { id: u32, ext: bool },
    Fr(u16),
}

/// Parses the exact-address forms. `None` for any other text, including a bare
/// hex id -- that stays the substring search it always was. The trailing `x`
/// means "extended frame", the same spelling the ID column and the record
/// filter use; it cannot be confused with a hex digit because `X` is not one.
fn parse_exact_addr(text: &str) -> Option<ExactAddr> {
    let t = text.trim().to_ascii_uppercase();
    if let Some(hex) = t.strip_prefix("ID:") {
        let (hex, ext) = match hex.strip_suffix('X') {
            Some(h) => (h, true),
            None => (hex, false),
        };
        let id = u32::from_str_radix(hex, 16).ok()?;
        return Some(ExactAddr::Can { id, ext });
    }
    let slot = t.strip_prefix("SLOT:")?.parse().ok()?;
    Some(ExactAddr::Fr(slot))
}

/// One signal-value condition from the filter text: `Name>10`,
/// `Name<=5`, `Name==3`, ... The name matches a decoded signal on the
/// frame, the comparison runs on the physical value.
#[derive(Clone, Debug, PartialEq)]
pub struct ValueCond {
    pub signal: String,
    pub op: CmpOp,
    pub value: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CmpOp {
    Gt,
    Ge,
    Lt,
    Le,
    Eq,
    Ne,
}

impl CmpOp {
    /// The comparison itself, shared by the CAN and the FlexRay side of the
    /// filter so one written condition cannot mean two things depending on which
    /// cable the row came off.
    pub fn holds(self, v: f64, want: f64) -> bool {
        match self {
            CmpOp::Gt => v > want,
            CmpOp::Ge => v >= want,
            CmpOp::Lt => v < want,
            CmpOp::Le => v <= want,
            CmpOp::Eq => v == want,
            CmpOp::Ne => v != want,
        }
    }
}

/// Parses one `Name<op>number` condition. Operators longest-first so
/// `>=` wins over `>`. `None` when the text is not a condition.
pub fn parse_value_cond(text: &str) -> Option<ValueCond> {
    let ops = [
        (">=", CmpOp::Ge),
        ("<=", CmpOp::Le),
        ("!=", CmpOp::Ne),
        ("==", CmpOp::Eq),
        (">", CmpOp::Gt),
        ("<", CmpOp::Lt),
        ("=", CmpOp::Eq),
    ];
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    for (sym, op) in ops {
        if let Some(pos) = t.find(sym) {
            let signal = t[..pos].trim().to_string();
            let value = t[pos + sym.len()..].trim().parse::<f64>().ok()?;
            if signal.is_empty() {
                return None;
            }
            return Some(ValueCond { signal, op, value });
        }
    }
    None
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
    /// The filtered, newest-first row cache the window draws (virtual
    /// scrolling: only the visible slice is submitted per frame).
    /// Rebuilt on the text gate; session state only. A double-ended queue
    /// because a steady run only *prepends* what arrived since the last gate
    /// (see [`RowsBuild`]), and prepending into a `Vec` would move every
    /// cached row each time.
    #[cfg(test)]
    pub(crate) rows: std::collections::VecDeque<TraceRow>,
    /// What [`crate::app::App::sync_trace_rows`] last built the cache from, or
    /// `None` when there is nothing to extend. Session state only.
    #[cfg(test)]
    pub(crate) rows_build: Option<RowsBuild>,
    /// Set when a column-header sort re-orders the cache: a sorted cache is no
    /// longer time-ordered, so the next refresh rebuilds it from scratch
    /// instead of prepending a newest-first batch on top. Session state.
    #[cfg(test)]
    pub(crate) rows_sorted: bool,
    /// The newest frame timestamp this window has revealed. Rows stream in
    /// batches on the text gate (see [`crate::app::App::sync_trace_rows`])
    /// instead of churning every frame; `u64::MAX` means everything so far.
    /// Survives ring wrap-around because committed rows only ever leave the
    /// front of the deque. Session state only.
    #[cfg(test)]
    pub(crate) shown_t_us: u64,
    /// Matching-row count as of the last refresh, for the throttled header.
    #[cfg(test)]
    pub(crate) shown_count: usize,
}

impl TraceWin {
    /// The filter lens, cloned out of the window: the per-gate row refresh
    /// walks the ring without holding the window borrowed. The three text
    /// fields are prepared here -- once per walk instead of once per row.
    pub fn filter_lens(&self) -> TraceFilter {
        // A `Name>10` style text is a signal-value condition, not an id/name
        // search.
        let value_conds: Vec<ValueCond> = parse_value_cond(&self.filter).into_iter().collect();
        // So is an exact address: `id:1AB` says which rows to keep, and searching
        // the text "ID:1AB" through the table as a substring would match nothing.
        let exact = parse_exact_addr(&self.filter);
        let query = (value_conds.is_empty() && exact.is_none())
            .then(|| self.filter.trim().to_ascii_uppercase())
            .filter(|q| !q.is_empty());
        TraceFilter {
            scope: self.scope,
            manual: self.manual.clone(),
            query,
            dir: self.dir,
            dbc_only: self.dbc_only,
            needle: parse_payload_pattern(&self.payload),
            flags_kind: self.flags_kind,
            from_s: self.time_from.trim().parse().ok(),
            to_s: self.time_to.trim().parse().ok(),
            value_conds,
            exact,
        }
    }

    /// The conditions that live in the collapsible 筛选 row *and actually
    /// filter*: with that row closed they keep hiding rows while nothing on
    /// screen says so, which reads as a broken table. Built on
    /// [`TraceWin::filter_lens`], so text that parses to nothing ("zz" in the
    /// payload box, "abc" in a time box) is not claimed as active -- the
    /// answer is what hides rows, not what is filled in. The main row's own
    /// controls (scope, text, direction) stay out because they are visible, and
    /// so does `fr_expand`: it adds rows, it never hides one.
    #[cfg(test)]
    pub fn hidden_conds(&self) -> Vec<&'static str> {
        let f = self.filter_lens();
        let mut conds = Vec::new();
        if f.needle.is_some() {
            conds.push("payload");
        }
        if f.flags_kind != 0 {
            conds.push("frame kind");
        }
        if f.dbc_only {
            conds.push("DBC only");
        }
        if f.from_s.is_some() || f.to_s.is_some() {
            conds.push("time range");
        }
        conds
    }
}

/// Parses the payload search text: hex pairs, spaces optional (`11 22 3F` or
/// `11223f`). An empty or unparseable pattern is `None` -- the walk then
/// ignores it instead of filtering every row away.
fn parse_payload_pattern(text: &str) -> Option<Vec<u8>> {
    let pat: String = text.chars().filter(|c| *c != ' ').collect();
    if pat.is_empty() || !pat.len().is_multiple_of(2) {
        return None;
    }
    (0..pat.len() / 2)
        .map(|i| u8::from_str_radix(&pat[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

/// What a Trace window's row cache was built from, kept so the next refresh
/// can tell whether it may just prepend the rows that arrived since
/// ([`crate::app::App::sync_trace_rows`]) or must walk the ring again. The
/// ring lengths are part of it because a cleared or overwritten ring is not
/// "the same ring with more rows", however the timestamps look.
#[derive(Clone, PartialEq)]
#[cfg(test)]
pub struct RowsBuild {
    lens: TraceFilter,
    /// Newest-first: the cache covers every matching row from this timestamp
    /// down (to the row cap, if the ring is longer than that). The next walk
    /// starts above it, so no row is missed and none is added twice.
    through_us: u64,
    can_len: usize,
    fr_len: usize,
    eth_len: usize,
    /// Whether FlexRay rows were expanded into signal child rows, which the
    /// lens does not carry.
    fr_expand: bool,
    /// Which cluster description each FlexRay bus was resolved against, as
    /// `(bus, Arc address)`. A frame row's child count was worked out from
    /// *that* description's schedule, and the draw resolves a child ordinal
    /// against whichever one the bus has now -- so a bus that gets a different
    /// description, or loses one, invalidates the cache even though nothing
    /// about the filter or the rings changed. The new `Arc` is allocated while
    /// the old one is still alive, so a reused address cannot hide a swap.
    fr_dbs: Vec<(u8, usize)>,
    /// The same identity for each Ethernet matrix: names, decode and DBC-only
    /// answers all come from it, so swapping the file must rebuild the rows.
    eth_dbs: Vec<(u8, usize)>,
    /// The matrix's frame-length convention; changing it changes which
    /// definition a row matches, and therefore its name and decoding.
    eth_len_includes_header: bool,
}

#[cfg(test)]
impl RowsBuild {
    /// A record of the walk that just produced a cache.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        lens: &TraceFilter,
        fr_expand: bool,
        through_us: u64,
        can_len: usize,
        fr_len: usize,
        eth_len: usize,
        fr_dbs: &[(u8, usize)],
        eth_dbs: &[(u8, usize)],
        eth_len_includes_header: bool,
    ) -> Self {
        Self {
            lens: lens.clone(),
            through_us,
            can_len,
            fr_len,
            eth_len,
            fr_expand,
            fr_dbs: fr_dbs.to_vec(),
            eth_dbs: eth_dbs.to_vec(),
            eth_len_includes_header,
        }
    }

    /// Whether a cache built here can be extended by a refresh with the given
    /// lens and rings: same filter, same expansion, the same description behind
    /// every FlexRay and Ethernet bus, and all three rings still holding
    /// everything this build saw (a cleared or restarted run does not).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn extends_to(
        &self,
        flt: &TraceFilter,
        fr_expand: bool,
        can_len: usize,
        fr_len: usize,
        eth_len: usize,
        top_us: u64,
        fr_dbs: &[(u8, usize)],
        eth_dbs: &[(u8, usize)],
        eth_len_includes_header: bool,
    ) -> bool {
        self.lens == *flt
            && self.fr_expand == fr_expand
            && self.fr_dbs == fr_dbs
            && self.eth_dbs == eth_dbs
            && self.eth_len_includes_header == eth_len_includes_header
            && top_us >= self.through_us
            // A batch stamped in the same microsecond as the last build is
            // newer by arrival order but invisible to the `t_us > through`
            // bound, so a growing ring at an unchanged top forces a rebuild.
            && !(top_us == self.through_us
                && (can_len != self.can_len || fr_len != self.fr_len || eth_len != self.eth_len))
            && can_len >= self.can_len
            && fr_len >= self.fr_len
            && eth_len >= self.eth_len
    }

    /// The timestamp a new row must be strictly after to be unseen.
    pub(crate) fn through(&self) -> u64 {
        self.through_us
    }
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
use crate::can::frame::{CanFrame, Direction, FrameFlags};
use crate::observe::{GfxSignal, GraphicsWindow, ValueRow, ValuesWindow};

/// Row identity for the move commands. Derived keys lose their display name
/// on the `derived:{id}` wire form, so those match by definition id alone.
fn same_row_key(a: &crate::observe::SigKey, b: &crate::observe::SigKey) -> bool {
    match (a, b) {
        (
            crate::observe::SigKey::Derived { id: left, .. },
            crate::observe::SigKey::Derived { id: right, .. },
        ) => left == right,
        _ => a == b,
    }
}

impl App {
    /// Adds or removes a signal in a Graphics/Values/State window's list
    /// (used by the Signal Selection popup).
    pub fn set_win_signal(&mut self, target: PopupTarget, key: crate::observe::SigKey, on: bool) {
        // Values rows carry a label and display settings; they are the old
        // Data and Monitor rows merged into one list.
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
                visible: true,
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

    /// Moves a Values row to slot `to` -- the index it should occupy after
    /// its own removal, clamped to the list. The drag-and-drop in the web
    /// sends one of these; the project snapshot picks the new order up.
    pub fn move_values_row(&mut self, window: usize, key: &crate::observe::SigKey, to: usize) {
        let Some(window) = self.values_windows.get_mut(window) else {
            return;
        };
        let Some(from) = window
            .rows
            .iter()
            .position(|row| same_row_key(&row.key, key))
        else {
            return;
        };
        let row = window.rows.remove(from);
        let to = to.min(window.rows.len());
        window.rows.insert(to, row);
    }

    /// One or two tile columns per Values window; the web command validates
    /// the value but the core keeps the clamp so project loads stay safe too.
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
            #[cfg(test)]
            rows: std::collections::VecDeque::new(),
            #[cfg(test)]
            rows_build: None,
            #[cfg(test)]
            rows_sorted: false,
            #[cfg(test)]
            shown_t_us: self.snap.trace.last().map(|f| f.t_us).unwrap_or(u64::MAX),
            #[cfg(test)]
            shown_count: self.snap.trace.len(),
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

    /// The FlexRay clusters a scope combo can offer: the ones configured in
    /// this session (description loaded and/or a watch attached) plus the
    /// ones that currently have rows, so replaying a multi-cluster log
    /// makes its clusters selectable without loading anything. The
    /// window's own choice is always kept, or a cluster would vanish from
    /// the list the moment its last row aged out of the ring.
    #[cfg(test)]
    pub fn fr_scope_buses(&self, chosen: SigScope) -> Vec<u8> {
        let mut buses: Vec<u8> = self
            .fr_buses
            .keys()
            .copied()
            .chain(self.snap.fr_watches.iter().map(|w| w.bus))
            .chain(self.snap.fr_aggs.iter().map(|a| a.bus))
            .collect();
        if let SigScope::FrBus(b) = chosen {
            buses.push(b);
        }
        buses.sort_unstable();
        buses.dedup();
        buses
    }

    /// Applies one Trace window's filter: scope, direction, DBC-only,
    /// payload search, frame kind, and ID/name substring. Production callers
    /// hold the lens already -- the row refresh and the export clone it once
    /// per walk -- so only the filter tests go through a window.
    #[cfg(test)]
    pub fn trace_match(&self, w: &TraceWin, f: &CanFrame) -> bool {
        self.trace_match_lens(&w.filter_lens(), f)
    }

    /// The filter as a borrowable value: the per-gate row refresh walks
    /// the ring against this without holding the window borrowed.
    pub fn trace_match_lens(&self, flt: &TraceFilter, f: &CanFrame) -> bool {
        if !Self::scope_match(flt.scope, &flt.manual, f.channel, f.id) {
            return false;
        }
        match flt.dir {
            1 => {
                if !matches!(f.dir, Direction::Rx) {
                    return false;
                }
            }
            2 if !matches!(f.dir, Direction::Tx) => {
                return false;
            }
            _ => {}
        }
        let name = self.message_name(f.channel, f.id, f.extended);
        if flt.dbc_only && name.is_none() {
            return false;
        }
        // An exact CAN address, class and all: standard 0x1AB and extended 0x1AB
        // are different rows. A `slot:` text names no CAN frame at all, so every
        // CAN row leaves -- the two numbering spaces do not translate into
        // each other here either.
        match flt.exact {
            Some(ExactAddr::Can { id, ext }) if f.id != id || f.extended != ext => return false,
            Some(ExactAddr::Fr(_)) => return false,
            Some(ExactAddr::Can { .. }) | None => {}
        }
        // With a value condition present the filter text IS the condition
        // (e.g. `EngineSpeed>100`), so the id/name search is skipped.
        if flt.value_conds.is_empty()
            && let Some(q) = &flt.query
        {
            let hex = format!("{:X}", f.id);
            let in_name = name.is_some_and(|n| n.to_ascii_uppercase().contains(q));
            if !hex.contains(q.as_str()) && !in_name {
                return false;
            }
        }
        // Payload byte search, against the pattern parsed once per lens.
        if let Some(needle) = &flt.needle
            && !f
                .payload()
                .windows(needle.len().max(1))
                .any(|w| w == needle.as_slice())
        {
            return false;
        }
        // Frame-kind filter: 0 any / 1 classic data / 2 FD / 3 RTR / 4 error.
        if let Some(ok) = (match flt.flags_kind {
            1 => Some(
                !f.flags.contains(FrameFlags::FD)
                    && !f.flags.contains(FrameFlags::RTR)
                    && !f.flags.contains(FrameFlags::ERROR),
            ),
            2 => Some(f.flags.contains(FrameFlags::FD)),
            3 => Some(f.flags.contains(FrameFlags::RTR)),
            4 => Some(f.flags.contains(FrameFlags::ERROR)),
            _ => None,
        }) && !ok
        {
            return false;
        }
        // Time-range check, against the bounds parsed once per lens: if either
        // end is set and the frame is outside it, drop the frame.
        let t_s = f.t_us as f64 / 1e6;
        if flt.from_s.is_some_and(|from| t_s < from) || flt.to_s.is_some_and(|to| t_s > to) {
            return false;
        }
        // Signal-value conditions written into the filter box, like
        // `EngineSpeed>100` (operators: > >= < <= == !=). The value is the one
        // the observers plot, decoded from the frame's model plan; a frame
        // nothing decodes is dropped, exactly as the FlexRay side does.
        for cond in &flt.value_conds {
            let Some(decoded) = self.model_can_decoded(f, false) else {
                return false;
            };
            let Some(entry) = decoded.iter().find(|entry| entry.name == cond.signal) else {
                return false;
            };
            if !cond.op.holds(entry.phys, cond.value) {
                return false;
            }
        }
        true
    }

    /// The FlexRay side of the same filter lens. FR rows carry no id,
    /// direction or frame kind, so those filters hide them rather than
    /// half-match: a CAN channel scope, `Tx` and a frame-kind pick all
    /// restrict the table to CAN, a FlexRay cluster scope keeps that
    /// cluster's rows and drops CAN, and a Manual scope admits exactly the
    /// slots the window hand-picked. "DBC only" asks whether this row's own
    /// cluster description schedules the arriving frame
    /// ([`App::fr_row_described`]) -- the same question the CAN side asks, not
    /// "is this a FlexRay row". The text filter matches the frame name the
    /// row shows (its cluster's description, else the name the log carried) or
    /// the slot number; payload search and the time range apply as on CAN.
    pub fn trace_fr_match(&self, flt: &TraceFilter, r: &crate::trace::FrRow) -> bool {
        if !Self::scope_match_fr(flt.scope, &flt.manual, r.bus, r.slot) {
            return false;
        }
        if flt.dir == 2 || flt.flags_kind != 0 {
            return false;
        }
        if flt.dbc_only && !self.fr_row_described(r) {
            return false;
        }
        // Signal-value conditions read the same way on both cables: the name is
        // looked up among the signals the frame *this row carries* declares, and
        // the comparison runs on the physical value the observers plot -- a row
        // cannot pass the filter at one number and draw its curve at another. A
        // row nothing decodes (no description, or a frame the schedule cannot
        // resolve at its cycle) drops out, exactly as a CAN frame its DBC does not
        // name does: a filtered table must not keep rows it cannot explain.
        for cond in &flt.value_conds {
            let Some(db) = self.fr_db(r.bus) else {
                return false;
            };
            let Some(ix) = db.frame_ix_at(r.slot, r.cycle, r.ab) else {
                return false;
            };
            let row = crate::trace::FrRow {
                bus: r.bus,
                t_us: r.t_us,
                ab: r.ab,
                slot: r.slot,
                cycle: r.cycle,
                payload: r.payload.clone(),
                header_crc: 0,
                flags: 0,
                name: r.name.clone(),
            };
            let Some(decoded) = self.model_fr_all_values(&row, ix) else {
                return false;
            };
            let Some(sig) = decoded.iter().find(|s| s.name == cond.signal) else {
                return false;
            };
            if !cond.op.holds(sig.phys, cond.value) {
                return false;
            }
        }
        // `id:` names a CAN frame, so FlexRay rows leave. `slot:13` is the
        // address a `13` substring search cannot isolate -- it matches 113 and
        // 130 too -- and this is the row that answers it exactly.
        match flt.exact {
            Some(ExactAddr::Can { .. }) => return false,
            Some(ExactAddr::Fr(want)) if r.slot != want => return false,
            Some(ExactAddr::Fr(_)) | None => {}
        }
        // The filter text is a name/number search for these rows: match the
        // name the row actually *displays* -- the cluster description's, or the
        // one the log carried -- plus the slot number. A row must never be
        // filtered out from under its own visible Name column, which is what
        // reading only the description used to do to a CANoe-logged frame name.
        // The address column reads `slot 13`, so that prefix is accepted and
        // ignored rather than searched for literally.
        if let Some(q) = &flt.query {
            let digits = q.strip_prefix("SLOT ").unwrap_or(q);
            let named = self
                .fr_row_name(r)
                .is_some_and(|n| n.to_ascii_uppercase().contains(q));
            if !named && !r.slot.to_string().contains(digits) {
                return false;
            }
        }
        // Payload byte search, against the pattern parsed once per lens.
        if let Some(needle) = &flt.needle
            && !r
                .payload
                .windows(needle.len().max(1))
                .any(|w| w == needle.as_slice())
        {
            return false;
        }
        let t_s = r.t_us as f64 / 1e6;
        if t_s < flt.from_s.unwrap_or(f64::MIN) || t_s > flt.to_s.unwrap_or(f64::MAX) {
            return false;
        }
        true
    }

    /// The ARXML frame definition a captured flow matches uniquely, if any.
    pub(crate) fn eth_flow_def(
        &self,
        bus: u8,
        key: &crate::aggregate::EthFlowKey,
    ) -> Option<&crate::eth::db::EthFrameDef> {
        let db = self.eth_db(bus)?;
        let flow = key.flow();
        match db.match_flow(&flow, self.eth_length_includes_header) {
            crate::eth::db::EthMatch::Unique(i) => db.frames.get(i),
            crate::eth::db::EthMatch::Ambiguous(_) | crate::eth::db::EthMatch::None => None,
        }
    }

    /// The Name cell for one captured Ethernet frame: its matrix frame name
    /// when the flow matches exactly one definition, the count when it is
    /// ambiguous, and the MAC pair when nothing describes it.
    pub(crate) fn eth_row_name(&self, f: &crate::eth::EthFrame) -> String {
        self.eth_flow_name(&crate::aggregate::EthFlowKey::of_frame(f))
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

    /// The Ethernet side of the same filter lens. Ethernet rows carry no CAN
    /// id or frame kind, so `id:`, `slot:` and a frame-kind pick hide them;
    /// direction, payload, time range, DBC-only and signal conditions apply
    /// as they do to CAN rows. "DBC only" means the capture flow matches
    /// exactly one ARXML frame, the same condition under which a row can be
    /// named and decoded. Text searches the Name cell's inputs (frame name,
    /// MAC pair, VLAN and EtherType) and the bus label.
    pub fn trace_eth_match(&self, flt: &TraceFilter, f: &crate::eth::EthFrame) -> bool {
        let key = crate::aggregate::EthFlowKey::of_frame(f);
        if !Self::scope_match_eth(flt.scope, &flt.manual, &key) {
            return false;
        }
        match (flt.dir, f.dir) {
            (1, crate::can::frame::Direction::Tx) => return false,
            (2, crate::can::frame::Direction::Rx) => return false,
            _ => {}
        }
        if flt.flags_kind != 0 || flt.exact.is_some() {
            return false;
        }
        let def = self.eth_flow_def(f.bus, &key);
        if flt.dbc_only && def.is_none() {
            return false;
        }
        // The Name cell shows either the definition's name or the MAC pair;
        // the search reads the same facts plus the L2 numbers the row's
        // identity is made of, so `0x0800` or a MAC finds the row too.
        if let Some(q) = &flt.query {
            let macs = format!(
                "{} {}",
                crate::eth::db::mac_text(&f.src),
                crate::eth::db::mac_text(&f.dst)
            )
            .to_ascii_uppercase();
            let named = def.is_some_and(|d| d.name.to_ascii_uppercase().contains(q));
            let numbered = macs.contains(q)
                || format!("ETH{}", f.bus).contains(q.as_str())
                || format!("{:04X}", f.ethertype).contains(q)
                || format!("0X{:04X}", f.ethertype).contains(q)
                || f.vlan.is_some_and(|v| v.to_string().contains(q));
            if !named && !numbered {
                return false;
            }
        }
        for cond in &flt.value_conds {
            let Some(def) = self.eth_flow_def(f.bus, &key) else {
                return false;
            };
            let Some(sig) = def
                .pdus
                .iter()
                .flat_map(|p| p.signals.iter())
                .find(|s| s.name == cond.signal)
            else {
                return false;
            };
            let Some(decoded) = self.model_eth_all_values(f.bus, &def.name, &f.payload) else {
                return false;
            };
            let Some(v) = decoded.iter().find(|s| s.name == sig.name).map(|s| s.phys) else {
                return false;
            };
            if !cond.op.holds(v, cond.value) {
                return false;
            }
        }
        if let Some(needle) = &flt.needle
            && !f
                .payload
                .windows(needle.len().max(1))
                .any(|w| w == needle.as_slice())
        {
            return false;
        }
        let t_s = f.t_us as f64 / 1e6;
        if t_s < flt.from_s.unwrap_or(f64::MIN) || t_s > flt.to_s.unwrap_or(f64::MAX) {
            return false;
        }
        true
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
    use std::collections::VecDeque;

    fn fr(t_us: u64, kids: u32) -> TraceRow {
        TraceRow::Fr(
            crate::trace::FrRow {
                bus: 0,
                t_us,
                ab: 2,
                slot: 5,
                cycle: 0,
                payload: vec![0],
                header_crc: 0,
                flags: 0,
                name: None,
            },
            kids,
        )
    }

    fn can(t_us: u64) -> TraceRow {
        TraceRow::Can(crate::can::frame::CanFrame {
            t_us,
            channel: 0,
            id: 0x100,
            extended: false,
            len: 2,
            data: [0; crate::can::frame::MAX_CAN_FD_LEN],
            dir: crate::can::frame::Direction::Rx,
            flags: crate::can::frame::FrameFlags::NONE,
        })
    }

    /// The Trace table scrolls in *table* rows while the cache holds one entry
    /// per frame, so the mapping between the two is the one place a row can end
    /// up drawn under the wrong frame -- and the headless harness never scrolls,
    /// so off-by-ones live at the boundaries, which is what this walks.
    #[test]
    fn table_rows_map_back_to_their_frame_row() {
        let rows: VecDeque<TraceRow> = vec![fr(10, 2), can(20), fr(30, 0)].into();
        let mut ends = Vec::new();
        assert_eq!(
            table_row_spans(&rows, &mut ends),
            5,
            "two children + the frame, the CAN row, and a frame with nothing under it"
        );
        assert_eq!(ends, vec![3, 4, 5], "each entry ends where the next begins");
        assert_eq!(locate_row(&ends, 0), (0, 0), "the frame row itself");
        assert_eq!(locate_row(&ends, 1), (0, 1), "its first child");
        assert_eq!(locate_row(&ends, 2), (0, 2), "its second child");
        assert_eq!(
            locate_row(&ends, 3),
            (1, 0),
            "the CAN row is its own table row"
        );
        assert_eq!(locate_row(&ends, 4), (2, 0), "no children, no extra row");
    }
}
