//! The node scripting language: a small C-flavoured source text compiled
//! to bytecode and run by a stack VM. Nothing here touches the bus --
//! scripts are pure code plus host calls; the node runtime wires them into
//! the core loop.
//!
//! # Language reference (v1)
//!
//! ```text
//! // Globals, functions, event handlers -- any order.
//! let base = 800;                     // int / float / bool / string
//!
//! fn limit(v) {                       // user functions, recursion OK
//!     if (v > 5000) { return 5000; }
//!     return v;
//! }
//!
//! on start { print("node up"); }      // once per measurement start
//!
//! on message 0x100 {                  // frame with this id arrives
//!     let rpm = sig(0x100, "RPM");    // latest published value (error if unseen)
//!     let cmd = EngineCmd.Target;     // same read by DBC message/signal name
//!     let tmp = EngineCmd["Target"];  // bracket form for non-identifier names
//!     send(0x200, rpm * 2);           // raw payload: int bytes 0..255
//! }
//!
//! on timer 50 {
//!     sys_set("Demo::Setpoint", 90);
//!     print(sys_get("Demo::Setpoint"));
//! }
//!
//! on message * {                      // every frame, whatever its id
//!     if (frame_dlc() > 0) { print(frame_id(), frame_byte(0)); }
//! }
//!
//! on errorFrame {                      // error frames only
//!     print("bus error");
//! }
//!
//! on timer 100 {                      // every 100 ms
//!     let buf = bytes(8);             // zero-filled byte buffer
//!     buf[0] = 0xAB;                  // element store (0..255)
//!     buf[1] |= 0x80;                 // compound stores: += -= *= /= %= &= |= ^= <<= >>=
//!     set_sig(buf, 0x200, "RPM", 1000 + random(0, 50));  // DBC encode
//!     send(0x200, buf);               // buffer as payload
//!     print("t", now(), limit(buf[0]));                  // text log
//! }
//!
//! on timer "resp" {                   // named one-shot: fires once per
//!     send(0x200, 0x40);              // `set_timer("resp", ms)` armed
//! }                                   // from any handler (e.g. on message)
//!
//! on message 0x300 {                  // dispatch on a value -- each case
//!     switch (frame_byte(0)) {        // is exclusive, no fallthrough
//!         case 1: { send(0x301, 1); }
//!         case 2: { send(0x302, 2); }
//!         default: { send(0x3FF, 0); }
//!     }
//! }
//! ```
//!
//! Types: int, float, bool, string, bytes (reference semantics). Math is
//! int-exact / float-promoting; `+` with a string concatenates. Bitwise
//! `& | ^ << >>` are int-only (floats do not promote; shifts outside
//! 0..64 are errors). Control flow: `if (..) .. else ..`, `while (..) ..`,
//! `for (init; cond; step) ..`, `switch (..) { case ..: }` with optional
//! `default:` (no fallthrough, no case-level break), `break`/`continue`
//! inside loops, early `return` inside functions.
//! Bytecode: constants + ops, stack VM
//! with per-callback instruction budget and frame-depth cap.
//!
//! Architecture seam for external libraries: host functions live in one
//! table ([`HOST_FNS`]) that the compiler resolves to `Op::CallHost(id)`
//! and the VM dispatches by the same index; anything else resolves at
//! runtime through the [`HostExternFn`] hook the embedder sets per node.
//! The seam does not change the bytecode format.

use std::collections::HashMap;

mod compiler;
pub mod debug;
mod lexer;
mod parser;
mod vm;

pub use vm::{TimerOp, Vm};

/// Structured detail of the first failure for one aggregated assertion name.
/// Kept so reports and the Tests panel can explain a failure without reading
/// any volatile Trace/Graphic history.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestFailure {
    /// Assertion builtin that failed: `test`, `expect_near`, ...
    pub kind: String,
    /// Human-readable failure detail shared by UI, Write and CLI text.
    pub message: String,
    pub expected: Option<f64>,
    pub actual: Option<f64>,
    pub tolerance: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestResult {
    pub name: String,
    /// How many times `test` evaluated this name.
    pub runs: u64,
    pub failures: u64,
    /// Source line of the latest call, for the editor's jump-to-line.
    pub line: u32,
    /// Simulation time of the latest call.
    pub time_s: f64,
    /// Source line of the first failure, when at least one call failed.
    pub failure_line: u32,
    /// Simulation time of the first failure.
    pub first_failure_time_s: Option<f64>,
    /// Simulation time of the latest failure.
    pub last_failure_time_s: Option<f64>,
    /// Detail of the first failure; survives later passing calls.
    pub failure: Option<TestFailure>,
}

impl TestResult {
    pub fn passed(&self) -> bool {
        self.failures == 0
    }

    /// Source line the UI should reveal: the first failed call when the
    /// assertion failed, otherwise the latest call.
    pub fn jump_line(&self) -> u32 {
        if self.failures > 0 && self.failure_line > 0 {
            self.failure_line
        } else {
            self.line
        }
    }

    /// `(line, time_s)` of the failure when failed, otherwise the latest
    /// call. Both UI and reports use this same location.
    pub fn location(&self) -> (u32, f64) {
        if self.failures > 0 {
            (
                self.jump_line(),
                self.first_failure_time_s.unwrap_or(self.time_s),
            )
        } else {
            (self.line, self.time_s)
        }
    }

    /// One-line failure localization shared by Write, Tests row and CLI text.
    pub fn failure_summary(&self) -> String {
        let (line, time) = self.location();
        let detail = self
            .failure
            .as_ref()
            .map(|failure| failure.message.as_str())
            .unwrap_or("assertion failed");
        let mut text = format!("line {line} at {time:.3} s: {detail}");
        if self.failures > 1
            && let Some(last) = self.last_failure_time_s
        {
            text.push_str(&format!(" ({} failures; last {last:.3} s)", self.failures));
        }
        text
    }
}

/// One SOME/IP datagram queued by `someip_send(…)`. The host owns the
/// transport and the ARXML field layout; the script supplies the payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SomeIpSend {
    pub bus: u8,
    pub service: u16,
    pub method: u16,
    pub client: u16,
    pub session: u16,
    pub message_type: u8,
    pub payload: Vec<u8>,
}

/// One instance of a catalog frame: the template path plus the physical
/// signal values written so far. Plain data, so copies are real copies.
#[derive(Clone, Debug, PartialEq)]
pub struct SomeIpTcpSend {
    pub host: String,
    pub port: u16,
    pub service: u16,
    pub method: u16,
    pub client: u16,
    pub session: u16,
    pub message_type: u8,
    pub payload: Vec<u8>,
}

/// CP Ethernet NM timing override, set from a script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NmTiming {
    pub repeat_ms: u64,
    pub ready_sleep_ms: u64,
    pub prepare_sleep_ms: u64,
    pub timeout_ms: u64,
}

/// Auto-reply payload for one service/method, set from a script. The core
/// uses it instead of zero-filled ARXML output fields when a method request
/// arrives for a locally offered service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SomeIpReply {
    pub service: u16,
    pub method: u16,
    pub return_code: u8,
    pub payload: Vec<u8>,
}

pub struct SomeIpOffer {
    pub bus: u8,
    pub service: u16,
    pub instance: u16,
    pub major: u8,
    pub minor: u32,
    pub ttl: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FrameInstance {
    pub path: String,
    pub values: std::collections::BTreeMap<String, f64>,
}

impl FrameInstance {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            values: std::collections::BTreeMap::new(),
        }
    }
}

/// A runtime value of the script language.
#[derive(Clone, Debug)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// A byte buffer with reference semantics: assignments and calls
    /// share the one buffer (like CANoe's message arrays), so `buf[0] = x`
    /// through any alias is visible everywhere. Arc + Mutex because the
    /// VM runs on the core thread and the value must stay Send.
    Bytes(std::sync::Arc<std::sync::Mutex<Vec<u8>>>),
    /// A bounded array (R2 语言增量): fixed length from `array(n)`,
    /// reference semantics like Bytes, elements are full values —
    /// calibration tables of floats, not just bytes. The length is the
    /// bound: an out-of-range index is a runtime error, and the size
    /// being constant keeps index domains analyzable.
    Array(std::sync::Arc<std::sync::Mutex<Vec<Value>>>),
    /// A frame instance (`frame(CAN1.EngineStatus)`), value semantics:
    /// assigning it to another variable copies the fields.
    Frame(FrameInstance),
}

impl PartialEq for Value {
    /// Bytes buffers compare by contents; everything else structurally.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Bytes(a), Value::Bytes(b)) => {
                *a.lock().expect("buffer poisoned") == *b.lock().expect("buffer poisoned")
            }
            (Value::Array(a), Value::Array(b)) => {
                *a.lock().expect("array poisoned") == *b.lock().expect("array poisoned")
            }
            (Value::Frame(a), Value::Frame(b)) => a == b,
            _ => false,
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Nil => write!(f, "nil"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(n) => write!(f, "{n}"),
            // Debug keeps a ".0" on whole floats so 3.0 never prints as 3.
            Value::Float(x) => write!(f, "{x:?}"),
            Value::Str(s) => write!(f, "{s}"),
            // Hex, the CAN-native reading of payload bytes.
            Value::Bytes(b) => {
                let b = b.lock().expect("buffer poisoned");
                let hex = b
                    .iter()
                    .map(|x| format!("{x:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                write!(f, "[{hex}]")
            }
            Value::Array(a) => {
                let a = a.lock().expect("array poisoned");
                let items = a.iter().map(|v| v.to_string()).collect::<Vec<_>>();
                write!(f, "[{}]", items.join(", "))
            }
            Value::Frame(frame) => write!(f, "<frame {}>", frame.path),
        }
    }
}

/// One instruction. Jumps store absolute instruction indices, patched by
/// the compiler; `Call` targets user function chunks, `CallHost` targets
/// the host function table.
#[derive(Clone, Copy, Debug)]
pub enum Op {
    Const(u16),
    GetGlobal(u16),
    SetGlobal(u16),
    GetLocal(u8),
    SetLocal(u8),
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Neg,
    Not,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Jump(u16),
    JumpIfFalse(u16),
    Call(u16, u8),
    CallHost(u16, u8),
    /// Runtime-resolved host extension call (external libraries, node
    /// builtins backed by host state): arg 0 is a constant-pool index of
    /// the function's name, arg 1 the argument count. The VM hands name
    /// and arguments to the host extension hook; an unclaimed name is a
    /// runtime error.
    CallExtern(u16, u8),
    GetIndex,
    SetIndex,
    /// Pops a frame instance and pushes the field's physical value (0 when
    /// the field was never written). Arg 0 is the field-name constant.
    GetFrameField(u16),
    /// Pops a numeric value and stores it into a frame field on the named
    /// local/global. The variable must hold a frame instance.
    SetFrameFieldLocal(u8, u16),
    SetFrameFieldGlobal(u16, u16),
    Pop,
    Return,
}

/// A compiled body of code: chunk 0 is the program main, the rest are
/// user functions and event handler bodies.
#[derive(Debug)]
pub struct Function {
    pub arity: usize,
    /// Function name, or the handler label for an event chunk.
    pub name: String,
    pub code: Vec<Op>,
    /// Sparse op-index -> source-line table (first op on each new line).
    /// Runtime errors resolve their line through this.
    pub lines: Vec<(u16, u32)>,
    /// Sparse op-index -> active local names, for debugger snapshots.
    pub local_marks: Vec<(u16, Vec<String>)>,
}

/// One compiled event handler: what triggers it and which chunk runs.
#[derive(Debug, Clone)]
pub struct Handler {
    pub kind: HandlerKind,
    pub chunk: u16,
}

/// The event kinds a node can react to. The node runtime feeds these; the
/// language only compiles the bodies.
#[derive(Clone, Debug, PartialEq)]
pub enum HandlerKind {
    Start,
    /// Measurement finished (manual Stop or the end of a replay). Checks
    /// that need the whole run belong here.
    Stop,
    /// A named action dispatched by a Panel button (`on panel_action`).
    /// `arg` is the optional local name receiving the control's numeric
    /// argument.
    PanelAction {
        name: String,
        arg: Option<String>,
    },
    /// A CAN frame id; `bus` restricts it to one channel (None = any).
    Message {
        id: u32,
        bus: Option<u8>,
    },
    /// A DBC-named message (`on message EngineStatus`). The node runtime
    /// resolves the name, id and frame class against its channel database at
    /// start, and refreshes the resolution when that database reloads.
    NamedMessage {
        name: String,
    },
    /// An extended frame with this numeric id (`on extended message`).
    /// Addresses extended frames whose numeric id sits inside the
    /// standard range, where plain `on message` cannot reach.
    ExtendedMessage {
        id: u32,
    },
    /// A named signal changed (`on signal "Message.Signal"`).
    Signal {
        name: String,
    },
    /// A system variable changed (`on sysvar "ns::name"`).
    SysVar {
        key: String,
    },
    /// Every frame on the channel (`on message *`).
    AnyMessage,
    /// A SOME/IP message for one service/method.
    SomeIp {
        service: u16,
        method: u16,
    },
    /// An error frame arrived (`on errorFrame`).
    ErrorFrame,
    Timer {
        period_ms: u64,
    },
    /// Fires once per `set_timer(name, ms)` arming.
    Oneshot {
        name: String,
    },
    /// A FlexRay frame arrived in this slot (`on fr slot 13`), on any cluster
    /// or on the one named (`on fr 0 slot 13`). Inside the handler `frame_id()`
    /// is the slot, `frame_dlc()`/`frame_byte()` read the payload, and
    /// `fr_cycle()` the cycle it arrived in. The node keeps its own CAN
    /// channel, so `send` from this handler is a CAN frame: FlexRay has no
    /// send path yet.
    FrSlot {
        bus: Option<u8>,
        slot: u16,
    },
}

/// The static label every `on message *` handler carries in the send
/// facts, shared by the compiler's attribution and the host's checks.
pub const WILDCARD_LABEL: &str = "<on message *>";

/// A compiled script, ready for the VM. Immutable after compilation --
/// VM state (globals, stacks) lives in [`Vm`].
#[derive(Debug)]
pub struct Script {
    pub constants: Vec<Value>,
    /// Global variable names, ordered by slot.
    pub globals: Vec<String>,
    pub functions: Vec<Function>,
    /// Event handlers in declaration order; the node runtime dispatches
    /// events against this table.
    pub handlers: Vec<Handler>,
    /// Host function names, ordered by id (mirrors [`HOST_FNS`] plus any
    /// future external registrations).
    pub host_fns: Vec<String>,
    /// `(message id, signal name)` pairs referenced by literal-argument
    /// `sig` / `set_sig` calls, deduped. Pure metadata for the host's
    /// load-time checks; the kernel itself attaches no meaning to them.
    pub signal_refs: Vec<(u32, String)>,
    /// Literal `set_sig` write values `(id, signal, value)` (only calls
    /// whose value constant-folded), for the host's range check.
    pub set_sig_values: Vec<(u32, String, f64)>,
    /// Named reads (`Message.Signal` / `Message["Signal Name"]`) as pairs
    /// from the sugar's desugaring. The names are literals, so the host
    /// can resolve them against the database at node start -- a typo is
    /// an assembly error, not a runtime surprise.
    pub named_signal_refs: Vec<(String, String)>,
    /// Dotted FlexRay reads `FR{n}.Signal`, deduped. The node resolves each
    /// name to its slot against the cluster description at start.
    pub fr_named_refs: Vec<(u8, String)>,
    /// Dotted Ethernet reads `ETH{n}.Frame.Signal`, deduped.
    pub eth_named_refs: Vec<(u8, String, String)>,
    /// Dotted reads that select the bus by its description name:
    /// `FR.Cluster.Signal` as `(cluster, signal)`, deduped.
    pub fr_bus_refs: Vec<(String, String)>,
    /// `ETH.Cluster.Frame.Signal` as `(cluster, frame, signal)`, deduped.
    pub eth_bus_refs: Vec<(String, String, String)>,
    /// R2 spike: sends whose `(from, id, extended)` the compiler derived
    /// statically. Pure metadata -- the runtime behaviour is unchanged.
    pub send_refs: Vec<(String, u32, bool)>,
    /// Sends whose id the compiler could not enumerate, with the reason.
    /// The fail-closed rule (roadmap §3) rejects those at compile time; the
    /// one declared exception is a forward of `frame_id()` out of
    /// `on message *`, which lands here instead.
    pub opaque_sends: Vec<String>,
    /// R2 response mapping: `(arming handler label, timer name)` for
    /// every literal `set_timer` call, attributed to its handler.
    pub timer_arms: Vec<(String, String)>,
    /// R2 静态事实表 -- 接收集：`on message <id>` / `on extended message
    /// <id>` 声明监听的 `(id, extended)`。`on message *` 不入列（无界）。
    pub recv_refs: Vec<(u32, bool)>,
    /// 脚本声明了 `on message *`（监听一切帧）。
    pub recv_wildcard: bool,
    /// System variables referenced by literal-argument `sys_get` /
    /// `sys_set` calls (`"ns::name"`), deduped. The host checks the set
    /// against the defined registry at node start.
    pub sysvar_refs: Vec<String>,
    /// Catalog frame paths a statically known `send_frame` may send. The host
    /// resolves and checks them at node start; a frame passed through a
    /// function parameter stays opaque instead.
    pub frame_sends: Vec<String>,
    /// Physical fields written on a statically known frame instance, as
    /// `(path, signal)`. The host checks each signal against its description
    /// at node start, so a typo is caught before the first send.
    pub frame_fields: Vec<(String, String)>,
    /// Constant field writes as `(path, signal, physical value)`, for the
    /// host's start-time range warning; the send itself still clamps.
    pub frame_consts: Vec<(String, String, f64)>,
}

impl Script {
    /// Does the wildcard handler itself transmit? A static send and a
    /// `frame_id()` forward both count: `on message *` receives the
    /// script's own frames too, so any send from that handler re-enters
    /// it -- the self-excitation loop the start check warns about.
    pub fn wildcard_sends(&self) -> bool {
        self.send_refs
            .iter()
            .any(|(from, _, _)| from == WILDCARD_LABEL)
            || self
                .opaque_sends
                .iter()
                .any(|s| s.starts_with(WILDCARD_LABEL))
    }

    /// The static response mapping: one row per one-shot timer handler --
    /// the events that arm it (handlers calling `set_timer` with its
    /// name) and the frames it sends. Periodic handlers are not
    /// responses and do not appear.
    pub fn response_map(&self) -> Vec<ResponseRow> {
        let mut out = Vec::new();
        for h in &self.handlers {
            let HandlerKind::Oneshot { name } = &h.kind else {
                continue;
            };
            let timer_label = format!("<on timer \"{name}\">");
            let armed_by: Vec<String> = self
                .timer_arms
                .iter()
                .filter(|(_, n)| n == name)
                .map(|(from, _)| from.clone())
                .collect();
            let sends: Vec<(u32, bool)> = self
                .send_refs
                .iter()
                .filter(|(from, _, _)| from == &timer_label)
                .map(|(_, id, ext)| (*id, *ext))
                .collect();
            out.push(ResponseRow {
                timer_label,
                armed_by,
                sends,
            });
        }
        out
    }
}

/// One row of the static response mapping: a one-shot timer handler,
/// the handlers that arm it, and the frames it sends.
#[derive(Debug, Clone, PartialEq)]
pub struct ResponseRow {
    pub timer_label: String,
    pub armed_by: Vec<String>,
    pub sends: Vec<(u32, bool)>,
}

/// `send_fd` marks a CAN send as FD even when the payload fits in 8 bytes.
pub const CAN_SEND_FD: u8 = 1 << 0;
/// `send_fd(..., true)` also switches the data-phase bitrate. BRS implies FD.
pub const CAN_SEND_BRS: u8 = 1 << 1;

/// One CAN frame queued by `send` / `send_fd`: identifier, forced-extended,
/// payload, and [`CAN_SEND_FD`] / [`CAN_SEND_BRS`] flags.
pub type ScriptSend = (u32, bool, Vec<u8>, u8);

/// The host functions every script can call. The compiler resolves names
/// to ids here; the VM implements the behaviour with the same indices.
/// External simulation components register additional entries here
/// later -- the language and bytecode format do not change.
pub const HOST_FNS: &[(&str, usize, usize)] = &[
    // (name, min_args, max_args)
    ("print", 1, 16),
    ("format", 1, 16),
    ("test", 2, 2),
    ("send", 1, 9),
    ("send_ext", 1, 9),
    ("send_frame", 1, 1),
    ("someip_send", 7, 7),
    ("someip_tcp_send", 8, 8),
    ("someip_offer", 6, 6),
    ("someip_reply", 4, 4),
    ("nm_timing", 4, 4),
    ("emit_value", 2, 2),
    ("sys_get", 1, 1),
    ("sys_set", 2, 2),
    ("now", 0, 0),
    ("sig", 2, 2),
    ("sig_named", 2, 2),
    ("fr_sig", 3, 3),
    ("fr_sig_named", 2, 2),
    ("fr_sig_bus", 2, 2),
    ("eth_sig", 3, 3),
    ("eth_sig_bus", 3, 3),
    ("derived", 1, 1),
    ("defined", 1, 1),
    ("bytes", 1, 1),
    ("len", 1, 1),
    ("set_period", 1, 1),
    ("stop_timer", 0, 0),
    ("set_timer", 2, 2),
    ("cancel_timer", 1, 1),
    ("frame_byte", 1, 1),
    ("frame_dlc", 0, 0),
    ("frame_id", 0, 0),
    ("frame_bus", 0, 0),
    ("frame_can_id", 0, 0),
    ("frame_slot", 0, 0),
    ("frame_signal", 1, 1),
    ("frame_cycle", 0, 0),
    ("someip_service", 0, 0),
    ("someip_method", 0, 0),
    ("someip_client", 0, 0),
    ("someip_session", 0, 0),
    ("someip_return", 0, 0),
    ("someip_len", 0, 0),
    ("someip_byte", 1, 1),
    ("fr_cycle", 0, 0),
    ("node_bus", 0, 0),
    ("random", 2, 2),
    ("srand", 1, 1),
    ("ramp", 3, 3),
    ("sine_wave", 3, 3),
    ("triangle", 3, 3),
    ("square", 3, 3),
    ("counter", 3, 3),
    ("bit_and", 2, 2),
    ("bit_or", 2, 2),
    ("bit_xor", 2, 2),
    ("bit_not", 1, 1),
    ("bit_shl", 2, 2),
    ("bit_shr", 2, 2),
    // Stimulus math: pure functions over floats, radians for trig.
    ("abs", 1, 1),
    ("floor", 1, 1),
    ("ceil", 1, 1),
    ("round", 1, 1),
    ("sin", 1, 1),
    ("cos", 1, 1),
    ("min", 2, 2),
    ("max", 2, 2),
    ("clamp", 3, 3),
    // R2 语言增量：有界定长数组（元素为任意值，引用语义）。
    ("array", 1, 1),
    // Appended last: the compiler resolves these names to ids by position, so an
    // earlier entry moving would invalidate every stored script's bytecode.
    ("fr_send", 3, 11),
    ("set_fr_sig", 4, 4),
    ("send_fd", 2, 3),
    ("send_fd_ext", 2, 3),
    // Stateful helpers (keys are string names, bounded per node).
    ("schmitt", 4, 4),
    ("debounce", 3, 3),
    ("rising", 2, 2),
    ("falling", 2, 2),
    ("edge_count", 2, 2),
    ("elapsed", 1, 1),
    ("moving_avg", 3, 3),
    // Assertions that aggregate into the same test report as `test`.
    ("expect_near", 4, 4),
    ("expect_signal", 5, 5),
    ("expect_frame", 3, 3),
    ("expect_count", 4, 4),
    // Script file I/O and indexed raw-log slicing. Appended last so existing
    // stored bytecode keeps its host-function ids.
    ("file_exists", 1, 1),
    ("file_read", 1, 1),
    ("file_write", 2, 2),
    ("file_append", 2, 2),
    ("slice_log", 4, 4),
];

/// Human-facing call shapes for the editor's completion popup. Kept beside
/// [`HOST_FNS`] so the language and the editor cannot drift; the node-level
/// builtins `set_sig`/`get_sig` are listed here too.
pub const SCRIPT_HELP: &[(&str, &str)] = &[
    ("print", "print(value, …)"),
    ("format", "format(\"text\", …)"),
    ("test", "test(\"name\", condition)"),
    (
        "expect_near",
        "expect_near(\"name\", actual, expected, tolerance)",
    ),
    (
        "expect_signal",
        "expect_signal(\"name\", \"Message\", \"Signal\", value, tolerance)",
    ),
    ("expect_frame", "expect_frame(\"name\", id, within_ms)"),
    (
        "expect_count",
        "expect_count(\"name\", id, count, within_ms)",
    ),
    ("schmitt", "schmitt(\"key\", value, low, high)"),
    ("debounce", "debounce(\"key\", value, stable_ms)"),
    ("rising", "rising(\"key\", condition)"),
    ("falling", "falling(\"key\", condition)"),
    ("edge_count", "edge_count(\"key\", condition)"),
    ("elapsed", "elapsed(\"key\")"),
    ("moving_avg", "moving_avg(\"key\", value, window)"),
    ("send", "send(id, byte, …)"),
    ("send_fd", "send_fd(id, buffer, brs = false)"),
    ("send_fd_ext", "send_fd_ext(id, buffer, brs = false)"),
    ("send_frame", "send_frame(frame_instance)"),
    (
        "someip_send",
        "someip_send(bus, service, method, client, session, type, payload)",
    ),
    (
        "someip_tcp_send",
        "someip_tcp_send(host, port, service, method, client, session, type, payload)",
    ),
    (
        "someip_offer",
        "someip_offer(bus, service, instance, ttl, major, minor)",
    ),
    (
        "someip_reply",
        "someip_reply(service, method, return_code, payload)",
    ),
    (
        "nm_timing",
        "nm_timing(repeat_ms, ready_sleep_ms, prepare_sleep_ms, timeout_ms)",
    ),
    ("frame", "frame(Bus.Frame)"),
    ("send_ext", "send_ext(id, byte, …)"),
    ("emit_value", "emit_value(\"Name\", value)"),
    ("sys_get", "sys_get(\"ns::name\")"),
    ("sys_set", "sys_set(\"ns::name\", value)"),
    ("now", "now()"),
    ("sig", "sig(id, \"Name\")"),
    ("sig_named", "sig_named(\"Message\", \"Signal\")"),
    ("fr_sig", "fr_sig(bus, slot, \"Name\")"),
    ("fr_sig_named", "fr_sig_named(bus, \"Name\")"),
    ("fr_sig_bus", "fr_sig_bus(\"Cluster\", \"Name\")"),
    ("eth_sig", "eth_sig(bus, \"Frame\", \"Signal\")"),
    (
        "eth_sig_bus",
        "eth_sig_bus(\"Cluster\", \"Frame\", \"Signal\")",
    ),
    ("derived", "derived(\"Name\")"),
    ("defined", "defined(value)"),
    ("bytes", "bytes(length)"),
    ("len", "len(value)"),
    ("set_period", "set_period(100ms)"),
    ("stop_timer", "stop_timer()"),
    ("set_timer", "set_timer(\"name\", 200ms)"),
    ("cancel_timer", "cancel_timer(\"name\")"),
    ("frame_byte", "frame_byte(index)"),
    ("frame_dlc", "frame_dlc()"),
    ("frame_id", "frame_id()"),
    ("frame_bus", "frame_bus()"),
    ("frame_can_id", "frame_can_id()"),
    ("frame_slot", "frame_slot()"),
    ("frame_signal", "frame_signal(\"Name\")"),
    ("frame_cycle", "frame_cycle()"),
    ("someip_service", "someip_service()"),
    ("someip_method", "someip_method()"),
    ("someip_client", "someip_client()"),
    ("someip_session", "someip_session()"),
    ("someip_return", "someip_return()"),
    ("someip_len", "someip_len()"),
    ("someip_byte", "someip_byte(index)"),
    ("fr_cycle", "fr_cycle()"),
    ("node_bus", "node_bus()"),
    ("random", "random(lo, hi)"),
    ("srand", "srand(seed)"),
    ("ramp", "ramp(lo, hi, period_us)"),
    ("sine_wave", "sine_wave(center, amplitude, period_us)"),
    ("triangle", "triangle(lo, hi, period_us)"),
    ("square", "square(lo, hi, period_us)"),
    ("counter", "counter(lo, hi, period_us)"),
    ("bit_and", "bit_and(a, b)"),
    ("bit_or", "bit_or(a, b)"),
    ("bit_xor", "bit_xor(a, b)"),
    ("bit_not", "bit_not(a)"),
    ("bit_shl", "bit_shl(value, bits)"),
    ("bit_shr", "bit_shr(value, bits)"),
    ("abs", "abs(x)"),
    ("floor", "floor(x)"),
    ("ceil", "ceil(x)"),
    ("round", "round(x)"),
    ("sin", "sin(radians)"),
    ("cos", "cos(radians)"),
    ("min", "min(a, b)"),
    ("max", "max(a, b)"),
    ("clamp", "clamp(value, lo, hi)"),
    ("array", "array(length)"),
    ("fr_send", "fr_send(bus, slot, byte, …)"),
    ("set_fr_sig", "set_fr_sig(bus, slot, \"Name\", value)"),
    ("set_sig", "set_sig(buffer, id, \"Name\", value)"),
    ("get_sig", "get_sig(buffer, id, \"Name\")"),
    ("file_exists", "file_exists(path)"),
    ("file_read", "file_read(path)"),
    ("file_write", "file_write(path, text)"),
    ("file_append", "file_append(path, text)"),
    ("slice_log", "slice_log(source, out, from_s, to_s)"),
];

/// What the host publishes for a script to read between events: the bus
/// clock in seconds, the latest physical value of every decoded
/// signal on the node's channel keyed by `(message id, signal name)`, the
/// latest value of every decoded **FlexRay** signal keyed by
/// `(cluster, slot, signal name)`, and the live system variables keyed by
/// `"namespace::name"`.
/// The node runtime refreshes this before each handler run.
///
/// The FlexRay signals are not filtered to the node's channel because a
/// FlexRay cluster is not a CAN channel: there is no "this node's cluster" to
/// scope by, so any script can read any cluster it names by index -- the same
/// number the Trace and Statistics windows print as `FR{n}`.
#[derive(Clone, Debug, Default)]
pub struct HostInput {
    pub now_s: f64,
    pub signals: HashMap<(u32, String), f64>,
    pub fr_signals: HashMap<(u8, u16, String), f64>,
    /// Ethernet signal values by `(bus, ARXML frame name, signal name)`.
    /// Decoded from the same per-flow aggregates the observers use.
    pub eth_signals: HashMap<(u8, String, String), f64>,
    pub sysvars: HashMap<String, f64>,
    /// Core-sampled derived channels by definition name, read with
    /// `derived("Name")`. Values are one lap old: the core samples the lane
    /// after the nodes of a step have run.
    pub derived_signals: HashMap<String, f64>,
}

/// A compile-time error, positioned at the offending source line and,
/// when the offending token is known, its character column.
#[derive(Clone, Debug)]
pub struct ScriptError {
    pub line: u32,
    pub col: Option<u32>,
    pub msg: String,
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.col {
            Some(col) => write!(f, "line {}:{col}: {}", self.line, self.msg),
            None => write!(f, "line {}: {}", self.line, self.msg),
        }
    }
}

/// Compiles source text into a [`Script`].
pub fn compile(src: &str) -> Result<Script, ScriptError> {
    let tokens = lexer::lex(src)?;
    let program = parser::parse(tokens)?;
    compiler::compile(program)
}

/// Compiles and runs source text, returning everything `print`ed.
#[cfg(test)]
pub(crate) fn run_for_output(src: &str) -> Result<Vec<String>, String> {
    let script = compile(src).map_err(|e| e.to_string())?;
    let mut vm = vm::Vm::new(script);
    vm.run().map_err(|e| e.to_string())?;
    Ok(vm.output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vm::Vm;

    fn out(src: &str) -> Vec<String> {
        run_for_output(src).expect("script should run")
    }

    fn err(src: &str) -> String {
        run_for_output(src).expect_err("script should fail")
    }

    #[test]
    fn arithmetic_precedence_and_mixed_numeric_promotion() {
        assert_eq!(out("print(1 + 2 * 3);"), ["7"]);
        assert_eq!(out("print((1 + 2) * 3);"), ["9"]);
        assert_eq!(out("print(7 % 3);"), ["1"]);
        // Int/Int stays exact; anything mixed promotes to float.
        assert_eq!(out("print(1 / 2);"), ["0"]);
        assert_eq!(out("print(1.0 / 2);"), ["0.5"]);
        assert_eq!(out("print(1 + 0.5);"), ["1.5"]);
        assert_eq!(out("print(-2 * 3.5);"), ["-7.0"]);
    }

    #[test]
    fn variables_and_strings() {
        let src = r#"
            let base = 800;
            let name = "node";
            print(name, "starts at", base);
            base = base + 100;
            print(base);
            print("tab\tquote\"done");
        "#;
        assert_eq!(out(src), ["node starts at 800", "900", "tab\tquote\"done"]);
    }

    #[test]
    fn control_flow_if_while_for() {
        assert_eq!(
            out("if (1 < 2) { print(\"lt\"); } else { print(\"ge\"); }"),
            ["lt"]
        );
        let src = r#"
            let sum = 0;
            let i = 1;
            while (i <= 4) {
                sum = sum + i;
                i = i + 1;
            }
            print(sum);
            for (let j = 0; j < 3; j = j + 1) {
                print("j", j);
            }
        "#;
        assert_eq!(out(src), ["10", "j 0", "j 1", "j 2"]);
    }

    #[test]
    fn functions_globals_and_recursion() {
        let src = r#"
            let calls = 0;
            fn add(a, b) {
                calls = calls + 1;
                return a + b;
            }
            fn fib(n) {
                if (n < 2) { return n; }
                return fib(n - 1) + fib(n - 2);
            }
            print(add(2, 3));
            print(fib(10));
            print(calls);
        "#;
        assert_eq!(out(src), ["5", "55", "1"]);
    }

    #[test]
    fn short_circuit_logic_skips_the_right_side() {
        let src = r#"
            let hits = 0;
            fn bump() {
                hits = hits + 1;
                return true;
            }
            if (false && bump()) { print("no"); }
            if (true || bump()) { print("yes"); }
            print(hits);
            print(!false, 1 == 1.0, 2 != 3, 1 <= 1, 2 > 1);
        "#;
        assert_eq!(out(src), ["yes", "0", "true true true true true"]);
    }

    #[test]
    fn compile_errors_name_the_line() {
        let e = err("let x = ;");
        assert!(e.contains("line 1"), "{e}");
        let e = err("print(nope);");
        assert!(e.contains("unknown"), "{e}");
        let e = err("fn f() { return 1; } return 2;");
        assert!(e.contains("outside"), "{e}");
    }

    #[test]
    fn compile_errors_name_the_column() {
        let e = compile("let ok = 1;\n    zz = ok;")
            .unwrap_err()
            .to_string();
        assert!(e.contains("line 2:5"), "{e}");
        let e = compile("on message 0x20000000 { }")
            .unwrap_err()
            .to_string();
        assert!(e.contains("line 1:12"), "{e}");
    }

    /// `else if` chains parse and execute correctly: the else block
    /// wraps a nested if-statement, so the chain falls through to the
    /// first true condition.
    #[test]
    fn else_if_chains_work() {
        let src = r#"
            let x = 2;
            if (x == 1) { print("one"); }
            else if (x == 2) { print("two"); }
            else if (x == 3) { print("three"); }
            else { print("other"); }
        "#;
        assert_eq!(out(src), ["two"]);

        // The else branch catches unmatched cases.
        let src2 = r#"
            let x = 9;
            if (x == 1) { print("one"); }
            else if (x == 2) { print("two"); }
            else { print("fallback"); }
        "#;
        assert_eq!(out(src2), ["fallback"]);
    }

    /// A per-node hook that returns `Ok(None)` is declining the name, so
    /// the call errors; with no hook at all the verdict is the same.
    #[test]
    fn a_host_hook_declines_unknown_names() {
        let script = compile("print(hooked_nothing());").unwrap();
        let mut vm = Vm::new(script);
        vm.host_extern = Some(Box::new(|_name, _args| Ok(None)));
        let e = vm.run().unwrap_err().to_string();
        assert!(e.contains("unknown function"), "{e}");
        // No hook at all: same verdict.
        let e = err("print(alsomissing());");
        assert!(e.contains("unknown function"), "{e}");
    }

    /// Waveform builtins answer in floats; the payload paths truncate so
    /// a wave can flow straight into a byte.
    #[test]
    fn payload_bytes_truncate_floats() {
        assert_eq!(
            out("let b = bytes(2); b[0] = ramp(0, 255, 1.0); print(b[0]);"),
            ["0"]
        );
        assert_eq!(
            err("send(0x100, 256);"),
            "line 1: send: data byte must be 0..255, got 256"
        );
    }

    #[test]
    fn runtime_errors_stop_the_vm() {
        assert!(err("print(1 / 0);").contains("zero"));
        assert!(err("print(1 % 0);").contains("zero"));
        assert!(err("if (1) { print(1); }").contains("bool"));
    }

    #[test]
    fn language_reference_example_compiles_and_runs() {
        // The doc-comment example at the top of this module, verbatim:
        // if this drifts, the reference is lying.
        let src = r#"
            let base = 800;

            fn limit(v) {
                if (v > 5000) { return 5000; }
                return v;
            }

            on start { print("node up"); }
        "#;
        let script = compile(src).unwrap();
        assert_eq!(script.handlers.len(), 1, "one on start handler");
        let start_chunk = script.handlers[0].chunk;
        let mut vm = Vm::new(script);
        vm.run().unwrap();
        vm.run_handler(start_chunk).unwrap();
        assert_eq!(vm.output, ["node up"]);
    }

    #[test]
    fn break_exits_while_and_for_loops() {
        assert_eq!(
            out(r#"
                    let n = 0;
                    while (true) {
                        n = n + 1;
                        if (n >= 3) { break; }
                    }
                    print(n);
                "#),
            ["3"]
        );
        assert_eq!(
            out(r#"
                    let s = 0;
                    for (let i = 0; i < 100; i = i + 1) {
                        s = s + i;
                        if (s > 10) { break; }
                    }
                    print(s);
                "#),
            ["15"]
        );
    }

    #[test]
    fn continue_skips_to_the_next_iteration() {
        // While: continue re-tests the condition.
        assert_eq!(
            out(r#"
                    let n = 0;
                    let evens = 0;
                    while (n < 10) {
                        n = n + 1;
                        if (n % 2 == 1) { continue; }
                        evens = evens + 1;
                    }
                    print(evens);
                "#),
            ["5"]
        );
        // For: continue still runs the step, or the loop would hang.
        assert_eq!(
            out(r#"
                    let s = 0;
                    for (let i = 0; i < 10; i = i + 1) {
                        if (i % 2 == 0) { continue; }
                        s = s + i;
                    }
                    print(s);
                "#),
            ["25"]
        );
        // Nested loops: continue binds to the innermost one.
        assert_eq!(
            out(r#"
                    let hits = 0;
                    for (let i = 0; i < 3; i = i + 1) {
                        for (let j = 0; j < 3; j = j + 1) {
                            if (j == 1) { continue; }
                            hits = hits + 1;
                        }
                    }
                    print(hits);
                "#),
            ["6"]
        );
    }

    #[test]
    fn break_and_continue_outside_a_loop_fail_to_compile() {
        assert!(
            compile("break;")
                .unwrap_err()
                .to_string()
                .contains("'break'")
        );
        assert!(
            compile("continue;")
                .unwrap_err()
                .to_string()
                .contains("'continue'")
        );
    }

    #[test]
    fn runtime_errors_name_the_source_line() {
        let src = "let a = 1;\nlet b = 2;\nprint(a / (b - b));";
        let e = err(src);
        assert!(e.contains("line 3"), "{e}");
    }

    #[test]
    fn the_budget_stops_runaway_loops() {
        let script = compile("while (true) { }").unwrap();
        let mut vm = Vm::new(script).with_budget(1_000);
        let e = vm.run().expect_err("budget must stop the loop");
        assert!(e.to_string().contains("budget"), "{e}");
    }

    #[test]
    fn deep_recursion_hits_the_frame_cap_not_the_host_stack() {
        let script = compile("fn f(n) { return f(n + 1); } print(f(0));").unwrap();
        let mut vm = Vm::new(script);
        let e = vm.run().expect_err("recursion must be capped");
        assert!(e.to_string().contains("recursion"), "{e}");
    }

    #[test]
    fn event_handlers_compile_into_a_table() {
        let script = compile(
            r#"
                on start { print("start"); }
                on message 0x100 { print("eng"); }
                on timer 100 { print("tick"); }
            "#,
        )
        .unwrap();
        assert_eq!(script.handlers.len(), 3);
        assert_eq!(script.handlers[0].kind, HandlerKind::Start);
        assert_eq!(
            script.handlers[1].kind,
            HandlerKind::Message {
                id: 0x100,
                bus: None
            }
        );
        assert_eq!(
            script.handlers[2].kind,
            HandlerKind::Timer { period_ms: 100 }
        );
        // Each body is its own chunk (main is chunk 0, handlers follow in
        // declaration order), invokable against the live state.
        let mut vm = Vm::new(script);
        for chunk in 1..=3u16 {
            vm.run_handler(chunk).unwrap();
        }
        assert_eq!(vm.output, ["start", "eng", "tick"]);
    }

    #[test]
    fn panel_action_handlers_compile_and_run() {
        let script = compile(
            r#"
                on panel_action("Start sequence") { print("go"); }
            "#,
        )
        .unwrap();
        assert_eq!(
            script.handlers[0].kind,
            HandlerKind::PanelAction {
                name: "Start sequence".into(),
                arg: None,
            }
        );
        let mut vm = Vm::new(script);
        vm.run_handler(1).unwrap();
        assert_eq!(vm.output, ["go"]);
    }

    #[test]
    fn panel_action_parameter_binds_the_control_value() {
        let script = compile(
            r#"
                on panel_action("Set", v) { print(v); }
            "#,
        )
        .unwrap();
        assert_eq!(
            script.handlers[0].kind,
            HandlerKind::PanelAction {
                name: "Set".into(),
                arg: Some("v".into()),
            }
        );
        assert_eq!(script.functions[1].arity, 1);
        let mut vm = Vm::new(script);
        vm.run_handler_with(1, Value::Float(7.5)).unwrap();
        assert_eq!(vm.output, ["7.5"]);
    }

    /// `on fr slot` is the receiving half of FlexRay programmability, and the
    /// cluster is part of its address: the two spellings compile to two
    /// different kinds, and neither is a CAN handler wearing a slot number.
    #[test]
    fn flexray_handlers_compile_to_their_slot_address() {
        let script = compile(
            r#"
                on fr slot 13 { print("any bus"); }
                on fr 0 slot 13 { print("fr0 only"); }
            "#,
        )
        .unwrap();
        assert_eq!(
            script
                .handlers
                .iter()
                .map(|h| h.kind.clone())
                .collect::<Vec<_>>(),
            vec![
                HandlerKind::FrSlot {
                    bus: None,
                    slot: 13
                },
                HandlerKind::FrSlot {
                    bus: Some(0),
                    slot: 13
                },
            ]
        );
        // Neither declares a CAN receive, so a slot number can never read as a
        // message id in the assembly checks that run on `recv_refs`.
        assert!(script.recv_refs.is_empty());
        let mut vm = Vm::new(script);
        for chunk in 1..=2u16 {
            vm.run_handler(chunk).unwrap();
        }
        assert_eq!(vm.output, ["any bus", "fr0 only"]);
    }

    /// The same address twice is a typo, not a second listener; and forwarding
    /// `frame_id()` from a FlexRay handler would put a frame on the CAN wire
    /// whose id happens to be the slot -- exactly the confusion the two
    /// spellings exist to prevent, so it names itself at compile time.
    #[test]
    fn flexray_handlers_get_the_same_sanity_checks() {
        let dup =
            compile("on fr slot 13 { }\n on fr slot 13 { }").expect_err("one address, one handler");
        assert!(dup.msg.contains("duplicate"), "{dup}");

        let fwd =
            compile("on fr slot 13 { send(frame_id()); }").expect_err("a slot is not a CAN id");
        assert!(fwd.msg.contains("slot"), "{fwd}");

        assert!(
            compile("on fr slot x { }").is_err(),
            "a slot has to be a number"
        );
        assert!(
            compile("on fr 0 frame 3 { }").is_err(),
            "only the slot form exists: a frame name would fire on part of the \
             arrivals a slot can carry"
        );
    }

    #[test]
    fn handler_bodies_run_against_shared_globals() {
        let script = compile(
            r#"
                let seen = 0;
                on message 0x200 { seen = seen + 1; print("seen", seen); }
            "#,
        )
        .unwrap();
        let chunk = script_chunk(
            &script,
            HandlerKind::Message {
                id: 0x200,
                bus: None,
            },
        );
        let mut vm = Vm::new(script);
        // The node runtime order: main once (globals initialize), then
        // handlers per event.
        vm.run().unwrap();
        vm.run_handler(chunk).unwrap();
        vm.run_handler(chunk).unwrap();
        assert_eq!(vm.output, ["seen 1", "seen 2"]);
    }

    /// Finds the compiled chunk of the first handler matching `kind`.
    fn script_chunk(script: &Script, kind: HandlerKind) -> u16 {
        script
            .handlers
            .iter()
            .find(|h| h.kind == kind)
            .map(|h| h.chunk)
            .expect("handler present")
    }

    #[test]
    fn handler_sanity_is_enforced() {
        assert!(
            compile("on start { } on start { }")
                .unwrap_err()
                .to_string()
                .contains("duplicate 'on start'")
        );
        assert!(
            compile("on message 0x100 { } on message 0x100 { }")
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
        assert!(
            compile("on message 0x20000000 { }")
                .unwrap_err()
                .to_string()
                .contains("29-bit")
        );
        assert!(
            compile("on timer 0 { }")
                .unwrap_err()
                .to_string()
                .contains("positive")
        );
        assert!(
            compile("on timer \"a\" { } on timer \"a\" { }")
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
        assert!(
            compile("on message * { } on message * { }")
                .unwrap_err()
                .to_string()
                .contains("duplicate 'on message *'")
        );
        assert!(
            compile("fn f() { on start { } }")
                .unwrap_err()
                .to_string()
                .contains("top level")
        );
    }

    #[test]
    fn hex_ids_lex_into_handler_kinds() {
        let script = compile("on message 0x7FF { }").unwrap();
        assert_eq!(
            script.handlers[0].kind,
            HandlerKind::Message {
                id: 0x7FF,
                bus: None
            },
            "the top of the standard id range"
        );
    }

    /// The editor's completion list is generated from this table, so every
    /// callable the compiler accepts must be described here (and nothing
    /// stale may remain).
    #[test]
    fn completion_help_covers_every_callable() {
        for (name, _, _) in HOST_FNS {
            assert!(
                SCRIPT_HELP.iter().any(|(candidate, _)| candidate == name),
                "missing completion help for {name}"
            );
        }
        for (name, usage) in SCRIPT_HELP {
            assert!(!usage.trim().is_empty(), "{name} has no usage text");
            let host = HOST_FNS.iter().any(|(candidate, _, _)| candidate == name);
            assert!(
                host || matches!(*name, "set_sig" | "get_sig" | "frame"),
                "stale completion help for {name}"
            );
        }
    }

    #[test]
    fn message_lists_and_bus_qualified_handlers_compile() {
        let script = compile(
            r#"
                on can 1 message 0x100, 0x200 { print("can"); }
                on message 0x300, 0x400 { print("any"); }
            "#,
        )
        .unwrap();
        let kinds: Vec<_> = script.handlers.iter().map(|h| h.kind.clone()).collect();
        assert_eq!(
            kinds,
            vec![
                HandlerKind::Message {
                    id: 0x100,
                    bus: Some(1)
                },
                HandlerKind::Message {
                    id: 0x200,
                    bus: Some(1)
                },
                HandlerKind::Message {
                    id: 0x300,
                    bus: None
                },
                HandlerKind::Message {
                    id: 0x400,
                    bus: None
                },
            ]
        );
        assert!(compile("on message 0x100, 0x100 { }").is_err());
    }

    #[test]
    fn signal_and_sysvar_change_handlers_compile() {
        let script = compile(
            r#"
                on signal "EngineStatus.RPM" { print("rpm changed"); }
                on sysvar "Demo::Setpoint" { print("sysvar changed"); }
            "#,
        )
        .unwrap();
        assert_eq!(
            script
                .handlers
                .iter()
                .map(|h| h.kind.clone())
                .collect::<Vec<_>>(),
            vec![
                HandlerKind::Signal {
                    name: "EngineStatus.RPM".into()
                },
                HandlerKind::SysVar {
                    key: "Demo::Setpoint".into()
                },
            ]
        );
        assert!(compile("on signal \"A\" { } on signal \"A\" { }").is_err());
    }

    #[test]
    fn state_helpers_and_expectations_run_in_the_vm() {
        let script = compile(
            r#"
                expect_near("near", 1.5, 1.4, 0.2);
                schmitt("h", 10, 2, 9);
                moving_avg("m", 4, 2);
                print(edge_count("e", true));
                expect_frame("seen", 0x100, 1000);
            "#,
        )
        .unwrap();
        let mut vm = Vm::new(script);
        vm.host_input.now_s = 1.0;
        vm.frame_events.push_back((0x100, 0.5));
        vm.run().unwrap();
        assert_eq!(vm.tests.len(), 2);
        assert!(vm.tests.iter().all(|t| t.failures == 0));
        assert_eq!(vm.flags.get("h"), Some(&true));
        assert!(vm.windows.contains_key("m"));
        assert_eq!(vm.edge_counts.get("e"), Some(&1));
    }

    #[test]
    fn failures_keep_first_location_and_structured_detail() {
        let script = compile(
            r#"expect_near("near", 1.0, 2.0, 0.5);
expect_near("near", 2.0, 2.0, 0.5);
expect_frame("missed", 0x100, 1000);
test("plain", false);"#,
        )
        .unwrap();
        let mut vm = Vm::new(script);
        vm.host_input.now_s = 1.25;
        vm.run().unwrap();
        assert_eq!(vm.tests.len(), 3);

        let near = &vm.tests[0];
        assert_eq!((near.runs, near.failures), (2, 1));
        assert_eq!(near.failure_line, 1);
        assert_eq!(near.failure_line, near.jump_line());
        assert_eq!(near.first_failure_time_s, Some(1.25));
        assert_eq!(near.last_failure_time_s, Some(1.25));
        assert_eq!(near.location(), (1, 1.25));
        let detail = near.failure.as_ref().expect("numeric failure detail");
        assert_eq!(detail.kind, "expect_near");
        assert_eq!(detail.expected, Some(2.0));
        assert_eq!(detail.actual, Some(1.0));
        assert_eq!(detail.tolerance, Some(0.5));
        assert_eq!(
            near.failure_summary(),
            "line 1 at 1.250 s: expected 2.0 ± 0.5, got 1.0"
        );

        let missed = &vm.tests[1];
        assert_eq!((missed.runs, missed.failures), (1, 1));
        assert_eq!(missed.failure_line, 3);
        let detail = missed.failure.as_ref().expect("frame failure detail");
        assert_eq!(detail.kind, "expect_frame");
        assert_eq!(detail.message, "no frame 0x100 seen within 1000 ms");

        let plain = &vm.tests[2];
        assert_eq!((plain.runs, plain.failures), (1, 1));
        assert_eq!(plain.failure_line, 4);
        assert_eq!(
            plain.failure.as_ref().expect("plain failure").message,
            "condition is false"
        );
    }
}
