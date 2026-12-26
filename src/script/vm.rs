//! The stack VM: executes a compiled [`Script`]. Frames are cheap and
//! capped; every executed instruction decrements a budget so a runaway
//! node callback can never wedge the host.

use super::{HostInput, Op, Script, Value};
use crate::sim::{SrcKind, ValueSrc, eval_phys};

/// Where `print` output goes. The node runtime drains it into its log ring.
/// here; tests collect into a `Vec<String>`.
pub trait OutSink {
    fn write_line(&mut self, text: String);
}

impl OutSink for Vec<String> {
    fn write_line(&mut self, text: String) {
        self.push(text);
    }
}

#[derive(Debug)]
pub struct VmError(pub String);

impl std::fmt::Display for VmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

struct Frame {
    chunk: usize,
    ip: usize,
    /// Stack index of this frame's local 0.
    base: usize,
}

const MAX_FRAMES: usize = 256;
const DEFAULT_BUDGET: u64 = 10_000_000;

/// A host-registered extension builtin: name-driven, argument list in,
/// optional result value out. `None` means "not one of mine" (the VM
/// then reports an unknown function).
pub type HostExternFn = Box<dyn FnMut(&str, &[Value]) -> Result<Option<Value>, String> + Send>;

/// Timer control requested by the running handler. `SetPeriod`/`Stop`
/// concern the running `on timer` body itself; `Arm`/`Cancel` address a
/// named one-shot and are meaningful from any handler. The node runtime
/// applies these after the run.
#[derive(Clone, Debug)]
pub enum TimerOp {
    SetPeriod(u64),
    Stop,
    Arm { name: String, ms: u64 },
    Cancel { name: String },
}

pub struct Vm {
    script: Script,
    globals: Vec<Value>,
    stack: Vec<Value>,
    frames: Vec<Frame>,
    budget: u64,
    steps: u64,
    /// Lines produced by `print`, in order.
    pub output: Vec<String>,
    /// Messages queued by `send` / `send_fd`: identifier, forced-extended
    /// bool, payload, and [`super::CAN_SEND_FD`] / [`super::CAN_SEND_BRS`]
    /// flags. `send` leaves FD to the payload length; `send_fd` forces it.
    /// The host drains this after each handler run and decides what "send"
    /// means (for a CAN node: a frame onto the bus).
    pub outbox: Vec<super::ScriptSend>,
    /// FlexRay slots queued by `fr_send(路, 槽, ...)`: the cluster index, the
    /// slot and the payload as typed. The FR twin of [`Vm::outbox`] -- the host
    /// drains this after each handler run and decides what "send" means (here:
    /// a row into the session, because no FlexRay port transmits yet).
    pub fr_outbox: Vec<(u8, u16, Vec<u8>)>,
    /// Frame instances queued by `send_frame(instance)`. The host resolves
    /// the catalog path, encodes the physical fields and sends one frame.
    pub frame_outbox: Vec<super::FrameInstance>,
    /// SOME/IP datagrams queued by `someip_send(…)`; the host builds the
    /// UDP/TCP frame and applies the transport.
    pub someip_outbox: Vec<super::SomeIpSend>,
    /// TCP SOME/IP datagrams queued by `someip_tcp_send`; the host owns the
    /// socket.
    pub someip_tcp_outbox: Vec<super::SomeIpTcpSend>,
    /// SD offers queued by `someip_offer`.
    pub someip_offer_outbox: Vec<super::SomeIpOffer>,
    /// Auto-reply payloads queued by `someip_reply`.
    pub someip_reply_outbox: Vec<super::SomeIpReply>,
    /// NM timing override queued by `nm_timing`.
    pub nm_timing_outbox: Vec<super::NmTiming>,
    /// Signal writes queued by `set_fr_sig(路, 槽, "Name", 值)`. The host holds
    /// the cluster description that says where the signal sits, so the encoding
    /// happens there, not in the kernel.
    pub fr_sig_sets: Vec<(u8, u16, String, f64)>,
    /// Values queued by `emit_value("Name", expr)`: derived signals the
    /// host publishes under this node's identity. The node runtime drains
    /// this after each handler run; the bus turns each emission into a
    /// synthetic subscription stream that Graphics and Data select like
    /// any database signal.
    pub emitted: Vec<(String, f64)>,
    /// System variable writes queued by `sys_set("ns::name", v)`. The
    /// node runtime drains this after each handler run; the bus clamps
    /// the value against the definition and publishes it.
    pub sys_sets: Vec<(String, f64)>,
    /// Host-published read values: the clock, latest signal values, and
    /// the live system variables (`sys_get` reads this).
    pub host_input: HostInput,
    /// Extension point for host-registered builtins (see
    /// [`HostExternFn`]). Called when the builtin table has no entry for
    /// a called name.
    pub host_extern: Option<HostExternFn>,
    /// Timer control queued by `set_period` / `stop_timer` inside the
    /// running handler. The node runtime drains and applies these after
    /// the run.
    pub timer_ops: Vec<TimerOp>,
    /// The triggering frame's payload bytes, set by the node runtime
    /// before `on message` handlers run. Empty outside of frame events.
    pub frame_bytes: Vec<u8>,
    /// The triggering frame's identifier, set alongside `frame_bytes`.
    /// What `frame_id()` reads; 0 outside of frame events.
    pub frame_id: u32,
    /// The bus the triggering frame arrived on: the CAN channel for
    /// `on message` handlers, the cluster index for `on fr slot`. Set with
    /// `frame_present`; what `this.bus` reads.
    pub frame_bus: u8,
    /// True while a frame handler is running. `this.*` outside one is a
    /// runtime error rather than a stale value from the previous event.
    pub frame_present: bool,
    /// True for a FlexRay arrival: `this.signal` then reads the slot's
    /// decoded table instead of the CAN `(id, name)` one.
    pub frame_is_fr: bool,
    /// The script node's own CAN channel: what `node.bus` reads.
    pub node_channel: u8,
    /// The owning script node, used to match debugger breakpoints.
    pub node_id: u64,
    /// SOME/IP event context, set while an `on someip` handler runs.
    pub someip_service: u16,
    pub someip_method: u16,
    pub someip_client: u16,
    pub someip_session: u16,
    pub someip_return: u8,
    pub someip_payload: Vec<u8>,
    /// Assertions recorded by `test(...)` since the node started.
    pub tests: Vec<crate::script::TestResult>,
    /// The communication cycle of a FlexRay arrival, set for `on fr slot`
    /// handlers only. What `fr_cycle()` reads; 0 outside those -- a CAN frame
    /// has no cycle number to give it.
    pub fr_cycle: u8,
    /// xorshift64 state for `random()`; re-seedable via `srand`.
    pub rng: u64,
    /// Message name → id, injected by the host from its database for
    /// Named reads (`sig_named`, from `Message.Signal` / brackets). Pure data: the kernel
    /// stays bus-free -- the host decides what the names mean.
    pub named_messages: std::collections::HashMap<String, u32>,
    /// `(cluster, signal name)` → slot, resolved from the cluster description
    /// for dotted FlexRay reads (`FR0.CarSpeed`). Missing means the name was
    /// unknown or ambiguous; `fr_sig(bus, slot, name)` is the explicit form.
    pub fr_named_slots: std::collections::HashMap<(u8, String), u16>,
    /// `(cluster name, signal)` → `(cluster index, slot)` for the named
    /// FlexRay form (`FR.PowerTrain.CarSpeed`). Filled at node start; names
    /// that are unknown or ambiguous stay out and read as a runtime error.
    pub fr_bus_named_slots: std::collections::HashMap<(String, String), (u8, u16)>,
    /// `(cluster name, frame, signal)` → cluster index for the named
    /// Ethernet form (`ETH.Body.Frame.Signal`).
    pub eth_bus_named_ids: std::collections::HashMap<(String, String, String), u8>,
    /// Last booleans for `schmitt` / `rising` / `falling`.
    pub flags: std::collections::HashMap<String, bool>,
    /// Last `(value, change time)` pairs for `debounce`.
    pub debounces: std::collections::HashMap<String, (f64, f64)>,
    /// Last timestamps for `elapsed`.
    pub marks: std::collections::HashMap<String, f64>,
    /// Rising-edge counts for `edge_count`.
    pub edge_counts: std::collections::HashMap<String, u64>,
    /// Bounded sample windows for `moving_avg`.
    pub windows: std::collections::HashMap<String, std::collections::VecDeque<f64>>,
    /// Bounded `(id, time)` frame arrivals, used by the `expect_*` helpers.
    /// A deque, not a Vec: dropping the oldest arrival is the common case
    /// once the window is full, and shifting a thousand entries per frame
    /// made a long replay quadratic in the window size.
    pub frame_events: std::collections::VecDeque<(u32, f64)>,
    /// One cached sparse index for repeated `slice_log` calls against the
    /// same source, so batch interval slicing builds the index once per run.
    slice_index: Option<(String, crate::log::time_index::LogTimeIndex)>,
}

impl Vm {
    pub fn new(script: Script) -> Self {
        let globals = vec![Value::Nil; script.globals.len()];
        Self {
            script,
            globals,
            stack: Vec::new(),
            frames: Vec::new(),
            budget: DEFAULT_BUDGET,
            steps: 0,
            output: Vec::new(),
            outbox: Vec::new(),
            fr_outbox: Vec::new(),
            frame_outbox: Vec::new(),
            someip_outbox: Vec::new(),
            someip_tcp_outbox: Vec::new(),
            someip_offer_outbox: Vec::new(),
            someip_reply_outbox: Vec::new(),
            nm_timing_outbox: Vec::new(),
            fr_sig_sets: Vec::new(),
            emitted: Vec::new(),
            sys_sets: Vec::new(),
            host_input: HostInput::default(),
            host_extern: None,
            timer_ops: Vec::new(),
            frame_bytes: Vec::new(),
            frame_id: 0,
            frame_bus: 0,
            frame_present: false,
            frame_is_fr: false,
            node_channel: 0,
            node_id: 0,
            someip_service: 0,
            someip_method: 0,
            someip_client: 0,
            someip_session: 0,
            someip_return: 0,
            someip_payload: Vec::new(),
            tests: Vec::new(),
            fr_cycle: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
            named_messages: std::collections::HashMap::new(),
            fr_named_slots: std::collections::HashMap::new(),
            fr_bus_named_slots: std::collections::HashMap::new(),
            eth_bus_named_ids: std::collections::HashMap::new(),
            flags: std::collections::HashMap::new(),
            debounces: std::collections::HashMap::new(),
            marks: std::collections::HashMap::new(),
            edge_counts: std::collections::HashMap::new(),
            windows: std::collections::HashMap::new(),
            frame_events: std::collections::VecDeque::new(),
            slice_index: None,
        }
    }

    #[cfg(test)]
    pub fn with_budget(mut self, budget: u64) -> Self {
        self.budget = budget;
        self
    }
    /// Re-arms the instruction budget for one callback: every handler run
    /// gets the full allowance, so a chatty node cannot starve its own
    /// later events.
    /// The named-read pairs the host needs when re-resolving
    /// its name→id map against a reloaded database.
    pub fn named_signal_refs(&self) -> &[(String, String)] {
        &self.script.named_signal_refs
    }

    /// The dotted FlexRay reads `(cluster, signal)` the host resolved to
    /// slots at start; re-resolved when the cluster description changes.
    pub fn fr_named_refs(&self) -> &[(u8, String)] {
        &self.script.fr_named_refs
    }

    /// The named-bus FlexRay reads, re-resolved when a description changes.
    pub fn fr_bus_refs(&self) -> &[(String, String)] {
        &self.script.fr_bus_refs
    }

    /// The named-bus Ethernet reads, re-resolved when a description changes.
    pub fn eth_bus_refs(&self) -> &[(String, String, String)] {
        &self.script.eth_bus_refs
    }

    pub fn reset_budget(&mut self, budget: u64) {
        self.budget = budget;
        self.steps = 0;
    }

    /// Runs the script main to completion. Re-running after an error is
    /// not supported (the state is left as the error hit it).
    pub fn run(&mut self) -> Result<(), VmError> {
        self.run_from(0)
    }

    /// Runs one handler chunk against the current VM state: globals keep
    /// their values between events, the value stack starts fresh. The node
    /// runtime delivers events this way.
    pub fn run_handler(&mut self, chunk: u16) -> Result<(), VmError> {
        self.stack.clear();
        self.run_from(chunk as usize)
    }

    /// Runs a handler that declares a parameter: the argument sits in
    /// local slot 0 for the whole run.
    pub fn run_handler_with(&mut self, chunk: u16, arg: Value) -> Result<(), VmError> {
        self.stack.clear();
        self.stack.push(arg);
        let result = self.run_from(chunk as usize);
        self.stack.clear();
        result
    }

    fn run_from(&mut self, chunk: usize) -> Result<(), VmError> {
        self.frames = vec![Frame {
            chunk,
            ip: 0,
            base: 0,
        }];
        loop {
            self.steps += 1;
            if self.steps > self.budget {
                return Err(VmError("instruction budget exceeded".into()));
            }
            let frame = self.frames.last().expect("run without a frame");
            let (chunk, ip) = (frame.chunk, frame.ip);
            if crate::script::debug::enabled_for(self.node_id)
                && let Some(line) = self.line_at(chunk, ip)
                && crate::script::debug::should_pause(self.node_id, line, self.frames.len())
            {
                let view = self.debug_view(line);
                crate::script::debug::wait_paused(view);
            }
            let Some(op) = self.script.functions[chunk].code.get(ip) else {
                return Err(VmError("code ran off its chunk".into()));
            };
            let op = *op;
            self.frames.last_mut().expect("frame").ip += 1;
            if let Err(e) = self.exec_op(op) {
                // Runtime errors name the line of the instruction that
                // produced them, via the chunk's line table.
                let line = self.line_at(chunk, ip);
                return Err(VmError(match line {
                    Some(line) => format!("line {line}: {}", e.0),
                    None => e.0,
                }));
            }
            if self.frames.is_empty() {
                self.stack.pop();
                return Ok(());
            }
        }
    }

    /// The source line recorded for `ip` in `chunk`, if any mark exists.
    fn line_at(&self, chunk: usize, ip: usize) -> Option<u32> {
        self.script.functions[chunk]
            .lines
            .iter()
            .rev()
            .find(|(op, _)| *op as usize <= ip)
            .map(|(_, line)| *line)
    }

    /// The line of the call currently executing: `ip` already points past
    /// its `CallHost`, exactly like runtime errors read it.
    fn call_line(&self) -> u32 {
        self.frames
            .last()
            .and_then(|frame| self.line_at(frame.chunk, frame.ip.saturating_sub(1)))
            .unwrap_or(0)
    }

    /// A debugger snapshot at the current instruction. The paused line is
    /// passed explicitly because `ip` points at the instruction *about* to
    /// run; caller frames point just past their `Call`.
    fn debug_view(&self, line: u32) -> crate::script::debug::DebugView {
        use crate::script::debug::{DebugFrame, DebugValue, DebugView};
        let functions = &self.script.functions;
        let mut stack = Vec::new();
        for (index, frame) in self.frames.iter().enumerate() {
            let function = functions
                .get(frame.chunk)
                .map(|function| function.name.clone())
                .unwrap_or_default();
            let frame_line = if index + 1 == self.frames.len() {
                line
            } else {
                self.line_at(frame.chunk, frame.ip.saturating_sub(1))
                    .unwrap_or(0)
            };
            stack.push(DebugFrame {
                function,
                line: frame_line,
            });
        }

        let mut locals = Vec::new();
        if let Some(frame) = self.frames.last()
            && let Some(function) = functions.get(frame.chunk)
            && let Some((_, names)) = function
                .local_marks
                .iter()
                .rev()
                .find(|(at, _)| *at as usize <= frame.ip)
        {
            for (index, name) in names.iter().enumerate() {
                locals.push(DebugValue {
                    name: name.clone(),
                    value: self
                        .stack
                        .get(frame.base + index)
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "<not set>".to_string()),
                });
            }
        }
        let globals = self
            .script
            .globals
            .iter()
            .enumerate()
            .map(|(index, name)| DebugValue {
                name: name.clone(),
                value: self
                    .globals
                    .get(index)
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            })
            .collect();

        DebugView {
            enabled: true,
            node: Some(self.node_id),
            paused: true,
            line: Some(line),
            function: self
                .frames
                .last()
                .and_then(|frame| functions.get(frame.chunk))
                .map(|function| function.name.clone()),
            breakpoints: Vec::new(),
            locals,
            globals,
            stack,
            note: None,
        }
    }

    fn exec_op(&mut self, op: Op) -> Result<(), VmError> {
        match op {
            Op::Const(c) => {
                let v = self.script.constants[c as usize].clone();
                self.stack.push(v);
            }
            Op::GetGlobal(g) => {
                let v = self
                    .globals
                    .get(g as usize)
                    .cloned()
                    .ok_or_else(|| VmError(format!("bad global slot {g}")))?;
                self.stack.push(v);
            }
            Op::SetGlobal(g) => {
                let v = self.pop()?;
                if g as usize >= self.globals.len() {
                    self.globals.resize(g as usize + 1, Value::Nil);
                }
                self.globals[g as usize] = v;
            }
            Op::GetLocal(n) => {
                let base = self.frames.last().expect("frame").base;
                let v = self
                    .stack
                    .get(base + n as usize)
                    .cloned()
                    .ok_or_else(|| VmError("read of an uninitialised local".into()))?;
                self.stack.push(v);
            }
            Op::SetLocal(n) => {
                let v = self.pop()?;
                let base = self.frames.last().expect("frame").base;
                let at = base + n as usize;
                let len = self.stack.len();
                if at >= len {
                    return Err(VmError("local slot out of range".into()));
                }
                self.stack[at] = v;
            }
            Op::Add => self.binary(|a, b| arith(a, b, Arith::Add))?,
            Op::Sub => self.binary(|a, b| arith(a, b, Arith::Sub))?,
            Op::Mul => self.binary(|a, b| arith(a, b, Arith::Mul))?,
            Op::Div => self.binary(|a, b| arith(a, b, Arith::Div))?,
            Op::Mod => self.binary(|a, b| arith(a, b, Arith::Mod))?,
            Op::BitAnd => self.binary(|a, b| bitwise(a, b, BitOp::And))?,
            Op::BitOr => self.binary(|a, b| bitwise(a, b, BitOp::Or))?,
            Op::BitXor => self.binary(|a, b| bitwise(a, b, BitOp::Xor))?,
            Op::Shl => self.binary(|a, b| bitwise(a, b, BitOp::Shl))?,
            Op::Shr => self.binary(|a, b| bitwise(a, b, BitOp::Shr))?,
            Op::Neg => {
                let v = self.pop()?;
                match v {
                    Value::Int(n) => {
                        let r = n
                            .checked_neg()
                            .ok_or_else(|| VmError("integer overflow".into()))?;
                        self.stack.push(Value::Int(r));
                    }
                    Value::Float(x) => self.stack.push(Value::Float(-x)),
                    other => return Err(VmError(format!("cannot negate {}", kind(&other)))),
                }
            }
            Op::Not => {
                let v = self.pop()?;
                match v {
                    Value::Bool(b) => self.stack.push(Value::Bool(!b)),
                    other => {
                        return Err(VmError(format!("'!' needs a bool, got {}", kind(&other))));
                    }
                }
            }
            Op::Eq | Op::Ne => {
                let (b, a) = self.pop2()?;
                if matches!(a, Value::Nil) || matches!(b, Value::Nil) {
                    return Err(VmError(
                        "cannot compare nil; check the read with defined(...)".into(),
                    ));
                }
                let equal = values_eq(&a, &b);
                self.stack.push(Value::Bool(if matches!(op, Op::Eq) {
                    equal
                } else {
                    !equal
                }));
            }
            Op::Lt => self.compare(|o| o == std::cmp::Ordering::Less)?,
            Op::Le => self.compare(|o| o != std::cmp::Ordering::Greater)?,
            Op::Gt => self.compare(|o| o == std::cmp::Ordering::Greater)?,
            Op::Ge => self.compare(|o| o != std::cmp::Ordering::Less)?,
            Op::GetIndex => {
                // (container, index) on the stack: byte buffers (elements
                // are bytes) and arrays (elements are full values).
                let idx = self.pop()?;
                let container = self.pop()?;
                let Value::Int(i) = idx else {
                    return Err(VmError("index must be an int".into()));
                };
                match container {
                    Value::Bytes(b) => {
                        let b = b.lock().expect("buffer poisoned");
                        let i = usize::try_from(i).unwrap_or(usize::MAX);
                        let byte = *b
                            .get(i)
                            .ok_or_else(|| VmError(format!("index {i} outside 0..{}", b.len())))?;
                        self.stack.push(Value::Int(byte as i64));
                    }
                    Value::Array(a) => {
                        let a = a.lock().expect("array poisoned");
                        let i = usize::try_from(i).unwrap_or(usize::MAX);
                        let v = a
                            .get(i)
                            .ok_or_else(|| VmError(format!("index {i} outside 0..{}", a.len())))?
                            .clone();
                        self.stack.push(v);
                    }
                    other => {
                        return Err(VmError(format!(
                            "indexing needs a buffer or array, got {}",
                            kind(&other)
                        )));
                    }
                }
            }
            Op::SetIndex => {
                // (container, index, value) on the stack.
                let value = self.pop()?;
                let idx = self.pop()?;
                let container = self.pop()?;
                let Value::Int(i) = idx else {
                    return Err(VmError("index must be an int".into()));
                };
                match container {
                    Value::Bytes(b) => {
                        // Floats truncate, matching `send`: a waveform value can
                        // flow straight into a buffer element.
                        let byte = match value {
                            Value::Int(n) => n,
                            Value::Float(f) if f.is_finite() => f.trunc() as i64,
                            other => {
                                return Err(VmError(format!(
                                    "buffer elements must be ints, got {}",
                                    kind(&other)
                                )));
                            }
                        };
                        if !(0..=255).contains(&byte) {
                            return Err(VmError(format!(
                                "buffer elements must be 0..255, got {byte}"
                            )));
                        }
                        let mut b = b.lock().expect("buffer poisoned");
                        let i = usize::try_from(i).unwrap_or(usize::MAX);
                        if i >= b.len() {
                            return Err(VmError(format!("index {i} outside 0..{}", b.len())));
                        }
                        b[i] = byte as u8;
                    }
                    Value::Array(a) => {
                        let mut a = a.lock().expect("array poisoned");
                        let i = usize::try_from(i).unwrap_or(usize::MAX);
                        if i >= a.len() {
                            return Err(VmError(format!("index {i} outside 0..{}", a.len())));
                        }
                        a[i] = value;
                    }
                    other => {
                        return Err(VmError(format!(
                            "index assignment needs a buffer or array, got {}",
                            kind(&other)
                        )));
                    }
                }
            }
            Op::Jump(t) => {
                self.frames.last_mut().expect("frame").ip = t as usize;
            }
            Op::JumpIfFalse(t) => {
                let v = self.pop()?;
                match v {
                    Value::Bool(false) => {
                        self.frames.last_mut().expect("frame").ip = t as usize;
                    }
                    Value::Bool(true) => {}
                    other => {
                        return Err(VmError(format!(
                            "condition must be a bool, got {}",
                            kind(&other)
                        )));
                    }
                }
            }
            Op::Call(idx, argc) => {
                if self.frames.len() >= MAX_FRAMES {
                    return Err(VmError("recursion too deep".into()));
                }
                let base = self.stack.len() - argc as usize;
                self.frames.push(Frame {
                    chunk: idx as usize,
                    ip: 0,
                    base,
                });
            }
            Op::CallHost(id, argc) => self.call_host(id as usize, argc as usize)?,
            Op::CallExtern(c, argc) => {
                // Runtime-resolved extension call: name from the
                // constant pool. Registered extern components claim
                // the name first; otherwise the host's per-node extern
                // hook answers. Unclaimed names are runtime errors --
                // the compiler cannot know what the host registers.
                let Value::Str(name) = self.script.constants[c as usize].clone() else {
                    return Err(VmError("extern name constant must be a string".into()));
                };
                if self.stack.len() < argc as usize {
                    return Err(VmError("stack underflow in extern call".into()));
                }
                let args: Vec<Value> = self.stack.split_off(self.stack.len() - argc as usize);
                // The per-node hook claims what it knows; an unclaimed name
                // (its Ok(None)) is a runtime error.
                let result = match self.host_extern.as_mut() {
                    Some(f) => f(&name, &args),
                    None => Ok(None),
                };
                match result {
                    Ok(Some(v)) => self.stack.push(v),
                    Ok(None) => return Err(VmError(format!("unknown function '{name}'"))),
                    Err(e) => return Err(VmError(e)),
                }
            }
            Op::GetFrameField(field) => {
                let value = self.pop()?;
                let Value::Frame(frame) = value else {
                    return Err(VmError("field read needs a frame instance".into()));
                };
                let Value::Str(name) = self.script.constants[field as usize].clone() else {
                    return Err(VmError("bad frame field constant".into()));
                };
                let v = frame.values.get(&name).copied().unwrap_or(0.0);
                self.stack.push(Value::Float(v));
            }
            Op::SetFrameFieldLocal(slot, field) => {
                self.set_frame_field(field, true, slot as u16)?;
            }
            Op::SetFrameFieldGlobal(slot, field) => {
                self.set_frame_field(field, false, slot)?;
            }
            Op::Pop => {
                self.pop()?;
            }
            Op::Return => {
                let rv = self.pop()?;
                let base = self.frames.last().expect("frame").base;
                self.stack.truncate(base);
                self.stack.push(rv);
                self.frames.pop();
            }
        }
        Ok(())
    }

    /// Stores one numeric field on a frame held by a local/global. The frame
    /// instance is plain data, so this mutates exactly that variable's copy.
    fn set_frame_field(&mut self, field: u16, local: bool, slot: u16) -> Result<(), VmError> {
        let value = self.pop()?;
        let number = match value {
            Value::Int(n) => n as f64,
            Value::Float(f) if f.is_finite() => f,
            other => {
                return Err(VmError(format!(
                    "frame signals take numbers, got {}",
                    kind(&other)
                )));
            }
        };
        let Value::Str(name) = self.script.constants[field as usize].clone() else {
            return Err(VmError("bad frame field constant".into()));
        };
        let target = if local {
            let base = self.frames.last().expect("frame").base;
            self.stack.get_mut(base + slot as usize)
        } else {
            self.globals.get_mut(slot as usize)
        };
        let Some(target) = target else {
            return Err(VmError("frame variable out of range".into()));
        };
        let Value::Frame(frame) = target else {
            return Err(VmError(format!(
                "\"{name}\" is not a frame instance; create one with frame(...)"
            )));
        };
        frame.values.insert(name, number);
        Ok(())
    }

    fn pop(&mut self) -> Result<Value, VmError> {
        self.stack
            .pop()
            .ok_or_else(|| VmError("stack empty".into()))
    }

    fn pop2(&mut self) -> Result<(Value, Value), VmError> {
        let b = self.pop()?;
        let a = self.pop()?;
        Ok((a, b))
    }

    fn binary(&mut self, f: impl Fn(Value, Value) -> Result<Value, String>) -> Result<(), VmError> {
        let (a, b) = self.pop2()?;
        let v = f(a, b).map_err(VmError)?;
        self.stack.push(v);
        Ok(())
    }

    fn compare(&mut self, want: impl Fn(std::cmp::Ordering) -> bool) -> Result<(), VmError> {
        let (a, b) = self.pop2()?;
        // Numeric ordering for int/float; lexicographic for strings.
        let ord = match (&a, &b) {
            (Value::Str(x), Value::Str(y)) => x.cmp(y),
            _ => {
                let (x, y) = (as_float(&a), as_float(&b));
                match x.partial_cmp(&y) {
                    Some(o) => o,
                    None => {
                        return Err(VmError(format!(
                            "cannot order {} and {}",
                            kind(&a),
                            kind(&b)
                        )));
                    }
                }
            }
        };
        self.stack.push(Value::Bool(want(ord)));
        Ok(())
    }

    fn number(value: &Value) -> Option<f64> {
        match value {
            Value::Int(n) => Some(*n as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }

    fn whole(value: &Value) -> Option<u64> {
        Self::number(value).and_then(|f| (f >= 0.0 && f.fract() == 0.0).then_some(f as u64))
    }

    fn vm_signal_named(&self, msg: &str, sig: &str) -> Option<f64> {
        let id = *self.named_messages.get(msg)?;
        self.host_input.signals.get(&(id, sig.to_string())).copied()
    }

    /// Aggregates one assertion into the same report `test()` writes.
    /// The first failure keeps its line, time and structured detail even
    /// when later calls of the same name pass.
    fn record_test(&mut self, name: String, ok: bool, failure: Option<crate::script::TestFailure>) {
        let line = self.call_line();
        let time_s = self.host_input.now_s;
        match self.tests.iter_mut().find(|result| result.name == name) {
            Some(result) => {
                result.runs += 1;
                result.line = line;
                result.time_s = time_s;
                if !ok {
                    result.failures += 1;
                    if result.failures == 1 {
                        result.failure_line = line;
                        result.first_failure_time_s = Some(time_s);
                        result.failure = Some(failure.unwrap_or_else(default_test_failure));
                    }
                    result.last_failure_time_s = Some(time_s);
                }
            }
            None => {
                let mut result = crate::script::TestResult {
                    name,
                    runs: 1,
                    failures: u64::from(!ok),
                    line,
                    time_s,
                    failure_line: 0,
                    first_failure_time_s: None,
                    last_failure_time_s: None,
                    failure: None,
                };
                if !ok {
                    result.failure_line = line;
                    result.first_failure_time_s = Some(time_s);
                    result.last_failure_time_s = Some(time_s);
                    result.failure = Some(failure.unwrap_or_else(default_test_failure));
                }
                self.tests.push(result);
            }
        }
    }

    fn call_host(&mut self, id: usize, argc: usize) -> Result<(), VmError> {
        if id >= self.script.host_fns.len() {
            return Err(VmError(format!("unknown host function {id}")));
        }
        let name = self.script.host_fns[id].clone();
        if self.stack.len() < argc {
            return Err(VmError("stack underflow in host call".into()));
        }
        let args: Vec<Value> = self.stack.split_off(self.stack.len() - argc);
        match name.as_str() {
            "print" => {
                let line = args
                    .iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join(" ");
                self.output.write_line(line);
            }
            "format" => {
                // format(fmt, v0, v1, ...): printf-style rendering into a
                // string -- the composed form feeds print / send logs /
                // emit_value labels without growing print's own signature.
                let Value::Str(fmt) = &args[0] else {
                    return Err(VmError("format(fmt, ...) needs a string fmt".into()));
                };
                let line = render_format(fmt, &args[1..]).map_err(VmError)?;
                self.stack.push(Value::Str(line));
                return Ok(());
            }
            "test" => {
                // test("name", condition): one assertion, aggregated by
                // name. A request without a bool is a script bug, not a
                // silent failure -- `defined(x) && x > 0` is the explicit
                // "not seen yet" form.
                let (Value::Str(name), Value::Bool(ok)) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "test(\"name\", condition) needs a string and a bool".into(),
                    ));
                };
                let failure = (!ok).then(|| crate::script::TestFailure {
                    kind: "test".to_string(),
                    message: "condition is false".to_string(),
                    expected: None,
                    actual: None,
                    tolerance: None,
                });
                self.record_test(name.clone(), *ok, failure);
                self.stack.push(Value::Nil);
                return Ok(());
            }
            "schmitt" => {
                let (Value::Str(key), raw_value, raw_lo, raw_hi) =
                    (&args[0], &args[1], &args[2], &args[3])
                else {
                    return Err(VmError(
                        "schmitt(key, value, low, high) needs a string and numbers".into(),
                    ));
                };
                let (Some(value), Some(lo), Some(hi)) = (
                    Self::number(raw_value),
                    Self::number(raw_lo),
                    Self::number(raw_hi),
                ) else {
                    return Err(VmError("schmitt needs numeric value/low/high".into()));
                };
                let mut state = *self.flags.get(key).unwrap_or(&false);
                if value >= hi {
                    state = true;
                } else if value <= lo {
                    state = false;
                }
                if self.flags.len() < 256 {
                    self.flags.insert(key.clone(), state);
                }
                self.stack.push(Value::Bool(state));
                return Ok(());
            }
            "debounce" => {
                let (Value::Str(key), raw_value, raw_ms) = (&args[0], &args[1], &args[2]) else {
                    return Err(VmError(
                        "debounce(key, value, stable_ms) needs a string and numbers".into(),
                    ));
                };
                let (Some(value), Some(ms)) = (Self::number(raw_value), Self::whole(raw_ms)) else {
                    return Err(VmError(
                        "debounce needs a numeric value and stable_ms".into(),
                    ));
                };
                let now = self.host_input.now_s;
                let (stable, since) = self.debounces.get(key).copied().unwrap_or((value, now));
                let (stable, since) = if value != stable {
                    (value, now)
                } else {
                    (stable, since)
                };
                let ready = now - since >= ms as f64 / 1000.0;
                let result = if ready {
                    stable
                } else {
                    self.debounces.get(key).map_or(stable, |v| v.0)
                };
                if self.debounces.len() < 256 {
                    self.debounces.insert(key.clone(), (stable, since));
                }
                self.stack.push(Value::Float(result));
                return Ok(());
            }
            "rising" | "falling" => {
                let (Value::Str(key), Value::Bool(current)) = (&args[0], &args[1]) else {
                    return Err(VmError(format!(
                        "{name}(key, condition) needs a string and a bool"
                    )));
                };
                let previous = *self.flags.get(key).unwrap_or(&false);
                let fired = if name == "rising" {
                    *current && !previous
                } else {
                    !*current && previous
                };
                if self.flags.len() < 256 {
                    self.flags.insert(key.clone(), *current);
                }
                self.stack.push(Value::Bool(fired));
                return Ok(());
            }
            "edge_count" => {
                let (Value::Str(key), Value::Bool(current)) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "edge_count(key, condition) needs a string and a bool".into(),
                    ));
                };
                let previous = *self.flags.get(key).unwrap_or(&false);
                let count = self.edge_counts.entry(key.clone()).or_insert(0);
                if *current && !previous {
                    *count = count.saturating_add(1);
                }
                if self.flags.len() < 256 {
                    self.flags.insert(key.clone(), *current);
                }
                self.stack.push(Value::Int(*count as i64));
                return Ok(());
            }
            "elapsed" => {
                let Value::Str(key) = &args[0] else {
                    return Err(VmError("elapsed(key) needs a string key".into()));
                };
                let now = self.host_input.now_s;
                let previous = self.marks.get(key).copied();
                if self.marks.len() < 256 {
                    self.marks.insert(key.clone(), now);
                }
                self.stack
                    .push(Value::Float(previous.map_or(0.0, |t| now - t)));
                return Ok(());
            }
            "moving_avg" => {
                let (Value::Str(key), raw_value, raw_window) = (&args[0], &args[1], &args[2])
                else {
                    return Err(VmError(
                        "moving_avg(key, value, window) needs a string and numbers".into(),
                    ));
                };
                let (Some(value), Some(window)) =
                    (Self::number(raw_value), Self::whole(raw_window))
                else {
                    return Err(VmError(
                        "moving_avg needs a numeric value and window".into(),
                    ));
                };
                let cap = window.clamp(1, 64) as usize;
                let samples = self.windows.entry(key.clone()).or_default();
                samples.push_back(value);
                while samples.len() > cap {
                    samples.pop_front();
                }
                let avg: f64 = samples.iter().sum::<f64>() / samples.len() as f64;
                if self.windows.len() > 256 {
                    self.windows.remove(key);
                }
                self.stack.push(Value::Float(avg));
                return Ok(());
            }
            "expect_near" => {
                let (Value::Str(name), raw_actual, raw_expected, raw_tol) =
                    (&args[0], &args[1], &args[2], &args[3])
                else {
                    return Err(VmError(
                        "expect_near(name, actual, expected, tol) needs a string and numbers"
                            .into(),
                    ));
                };
                let (Some(a), Some(b), Some(tol)) = (
                    Self::number(raw_actual),
                    Self::number(raw_expected),
                    Self::number(raw_tol),
                ) else {
                    return Err(VmError(
                        "expect_near needs numeric actual/expected/tolerance".into(),
                    ));
                };
                let tolerance = tol.abs();
                let ok = (a - b).abs() <= tolerance;
                let failure = (!ok).then(|| {
                    test_failure(
                        "expect_near",
                        format!(
                            "expected {} ± {}, got {}",
                            fmt_test_number(b),
                            fmt_test_number(tolerance),
                            fmt_test_number(a)
                        ),
                        Some(b),
                        Some(a),
                        Some(tolerance),
                    )
                });
                self.record_test(name.clone(), ok, failure);
                self.stack.push(Value::Nil);
                return Ok(());
            }
            "expect_signal" => {
                let (Value::Str(name), Value::Str(msg), Value::Str(sig), raw_expected, raw_tol) =
                    (&args[0], &args[1], &args[2], &args[3], &args[4])
                else {
                    return Err(VmError("expect_signal(name, message, signal, value, tol) needs strings and numbers".into()));
                };
                let (Some(expected), Some(tol)) =
                    (Self::number(raw_expected), Self::number(raw_tol))
                else {
                    return Err(VmError(
                        "expect_signal needs numeric value/tolerance".into(),
                    ));
                };
                let value = self.vm_signal_named(msg, sig);
                let tolerance = tol.abs();
                let ok = value.is_some_and(|v| (v - expected).abs() <= tolerance);
                let failure = (!ok).then(|| {
                    let message = match value {
                        Some(actual) => format!(
                            "expected {} ± {}, got {}",
                            fmt_test_number(expected),
                            fmt_test_number(tolerance),
                            fmt_test_number(actual)
                        ),
                        None => format!(
                            "signal {msg}.{sig} not seen (expected {} ± {})",
                            fmt_test_number(expected),
                            fmt_test_number(tolerance)
                        ),
                    };
                    test_failure(
                        "expect_signal",
                        message,
                        Some(expected),
                        value,
                        Some(tolerance),
                    )
                });
                self.record_test(name.clone(), ok, failure);
                self.stack.push(Value::Nil);
                return Ok(());
            }
            "expect_frame" => {
                let (Value::Str(name), raw_id, raw_ms) = (&args[0], &args[1], &args[2]) else {
                    return Err(VmError(
                        "expect_frame(name, id, within_ms) needs a string and numbers".into(),
                    ));
                };
                let (Some(id), Some(ms)) = (Self::whole(raw_id), Self::whole(raw_ms)) else {
                    return Err(VmError("expect_frame needs numeric id/within_ms".into()));
                };
                let cutoff = self.host_input.now_s - ms as f64 / 1000.0;
                let ok = self
                    .frame_events
                    .iter()
                    .any(|(seen, at)| *seen as u64 == id && *at >= cutoff);
                let failure = (!ok).then(|| {
                    test_failure(
                        "expect_frame",
                        format!("no frame {id:#x} seen within {ms} ms"),
                        None,
                        None,
                        None,
                    )
                });
                self.record_test(name.clone(), ok, failure);
                self.stack.push(Value::Nil);
                return Ok(());
            }
            "expect_count" => {
                let (Value::Str(name), raw_id, raw_count, raw_ms) =
                    (&args[0], &args[1], &args[2], &args[3])
                else {
                    return Err(VmError(
                        "expect_count(name, id, count, within_ms) needs a string and numbers"
                            .into(),
                    ));
                };
                let (Some(id), Some(want), Some(ms)) = (
                    Self::whole(raw_id),
                    Self::whole(raw_count),
                    Self::whole(raw_ms),
                ) else {
                    return Err(VmError(
                        "expect_count needs numeric id/count/within_ms".into(),
                    ));
                };
                let cutoff = self.host_input.now_s - ms as f64 / 1000.0;
                let seen = self
                    .frame_events
                    .iter()
                    .filter(|(frame, at)| *frame as u64 == id && *at >= cutoff)
                    .count() as u64;
                let ok = seen == want;
                let failure = (!ok).then(|| {
                    test_failure(
                        "expect_count",
                        format!("expected {want} frame(s) {id:#x} within {ms} ms, saw {seen}"),
                        Some(want as f64),
                        Some(seen as f64),
                        None,
                    )
                });
                self.record_test(name.clone(), ok, failure);
                self.stack.push(Value::Nil);
                return Ok(());
            }
            "now" => {
                // Producing calls must return before the tail push below:
                // the pushed value IS the call's result.
                self.stack.push(Value::Float(self.host_input.now_s));
                return Ok(());
            }
            "sig" => {
                // sig(id, "Name"): the latest physical value the host
                // published for that signal on this node's channel.
                let (Value::Int(id), Value::Str(sig)) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "sig(id, \"Name\") needs an int and a string".into(),
                    ));
                };
                match self.host_input.signals.get(&(*id as u32, sig.clone())) {
                    Some(v) => self.stack.push(Value::Float(*v)),
                    None => self.stack.push(Value::Nil),
                }
                return Ok(());
            }
            "sig_named" => {
                // sig_named("Message", "Signal") -- the named-read
                // sugar. The host injected the message-name → id map from
                // its database at start; the read then behaves exactly
                // like `sig`.
                let (Value::Str(msg), Value::Str(sig)) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "sig_named(\"Message\", \"Signal\") needs two strings".into(),
                    ));
                };
                let Some(&id) = self.named_messages.get(msg) else {
                    return Err(VmError(format!("sig_named: unknown message {msg:?}")));
                };
                match self.host_input.signals.get(&(id, sig.clone())) {
                    Some(v) => self.stack.push(Value::Float(*v)),
                    None => self.stack.push(Value::Nil),
                }
                return Ok(());
            }
            // `fr_sig(cluster, slot, "Name")`: the same read for a FlexRay
            // signal, addressed by the cluster index the tables print as
            // `FR{n}` and the slot number. Slot rather than frame because the
            // slot is what the schedule and the received row agree on; a slot
            // held by several frames in turn resolves through the frame that
            // actually arrived, so the value is that frame's decoding of it.
            "fr_sig" => {
                let (Value::Int(bus), Value::Int(slot), Value::Str(sig)) =
                    (&args[0], &args[1], &args[2])
                else {
                    return Err(VmError(
                        "fr_sig(cluster, slot, \"Name\") needs two ints and a string".into(),
                    ));
                };
                let key = (*bus as u8, *slot as u16, sig.clone());
                match self.host_input.fr_signals.get(&key) {
                    Some(v) => self.stack.push(Value::Float(*v)),
                    None => self.stack.push(Value::Nil),
                }
                return Ok(());
            }
            // `derived("Name")`: a core-sampled math channel, addressed by
            // its definition name. There is no id to type and no bus to
            // guess, which is why it does not overload `sig`. A lane that has
            // not produced its first sample reads nil, the same as an unseen
            // bus signal; `defined()` is the explicit guard.
            "derived" => {
                let Value::Str(name) = &args[0] else {
                    return Err(VmError("derived(\"Name\") needs a string".into()));
                };
                match self.host_input.derived_signals.get(name) {
                    Some(value) => self.stack.push(Value::Float(*value)),
                    None => self.stack.push(Value::Nil),
                }
                return Ok(());
            }
            // `fr_sig_named(cluster, "Name")`: the dotted FlexRay read. The
            // host resolved the signal name to its slot against the cluster
            // description at start; an ambiguous/unknown name stays unmapped.
            "fr_sig_named" => {
                let (Value::Int(bus), Value::Str(sig)) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "fr_sig_named(bus, \"Name\") needs an int and a string".into(),
                    ));
                };
                let bus = u8::try_from(*bus)
                    .map_err(|_| VmError("fr_sig_named: bus out of range (0..255)".into()))?;
                let Some(&slot) = self.fr_named_slots.get(&(bus, sig.clone())) else {
                    return Err(VmError(format!(
                        "fr_sig_named: \"{sig}\" is unknown or ambiguous on FR{bus}; \
                         use fr_sig({bus}, slot, \"{sig}\")"
                    )));
                };
                match self.host_input.fr_signals.get(&(bus, slot, sig.clone())) {
                    Some(v) => self.stack.push(Value::Float(*v)),
                    None => self.stack.push(Value::Nil),
                }
                return Ok(());
            }
            // `fr_sig_bus("Cluster", "Name")`: the named-cluster form.
            "fr_sig_bus" => {
                let (Value::Str(bus_name), Value::Str(sig)) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "fr_sig_bus(\"Cluster\", \"Name\") needs two strings".into(),
                    ));
                };
                let Some(&(bus, slot)) = self
                    .fr_bus_named_slots
                    .get(&(bus_name.clone(), sig.clone()))
                else {
                    return Err(VmError(format!(
                        "fr_sig_bus: cluster {bus_name:?} or signal {sig:?} is unknown or \
                         ambiguous; use the FR index form (see the node's [check] log)"
                    )));
                };
                match self.host_input.fr_signals.get(&(bus, slot, sig.clone())) {
                    Some(v) => self.stack.push(Value::Float(*v)),
                    None => self.stack.push(Value::Nil),
                }
                return Ok(());
            }
            // `eth_sig(bus, "Frame", "Signal")`: the dotted Ethernet read.
            "eth_sig" => {
                let (Value::Int(bus), Value::Str(frame), Value::Str(sig)) =
                    (&args[0], &args[1], &args[2])
                else {
                    return Err(VmError(
                        "eth_sig(bus, \"Frame\", \"Signal\") needs an int and two strings".into(),
                    ));
                };
                let bus = u8::try_from(*bus)
                    .map_err(|_| VmError("eth_sig: bus out of range (0..255)".into()))?;
                match self
                    .host_input
                    .eth_signals
                    .get(&(bus, frame.clone(), sig.clone()))
                {
                    Some(v) => self.stack.push(Value::Float(*v)),
                    None => self.stack.push(Value::Nil),
                }
                return Ok(());
            }
            // `eth_sig_bus("Cluster", "Frame", "Signal")`: the named-cluster
            // Ethernet read.
            "eth_sig_bus" => {
                let (Value::Str(bus_name), Value::Str(frame), Value::Str(sig)) =
                    (&args[0], &args[1], &args[2])
                else {
                    return Err(VmError(
                        "eth_sig_bus(\"Cluster\", \"Frame\", \"Signal\") needs three strings"
                            .into(),
                    ));
                };
                let Some(&bus) =
                    self.eth_bus_named_ids
                        .get(&(bus_name.clone(), frame.clone(), sig.clone()))
                else {
                    return Err(VmError(format!(
                        "eth_sig_bus: cluster {bus_name:?}, frame {frame:?} or signal {sig:?} \
                         is unknown or ambiguous; use the ETH index form (see the node's \
                         [check] log)"
                    )));
                };
                match self
                    .host_input
                    .eth_signals
                    .get(&(bus, frame.clone(), sig.clone()))
                {
                    Some(v) => self.stack.push(Value::Float(*v)),
                    None => self.stack.push(Value::Nil),
                }
                return Ok(());
            }
            // `send` / `send_ext`: identical argument shapes; the ext form
            // always travels extended, even for ids inside the standard
            // range (that is its whole point). `send(id, b0, ...)` or
            // `send(id, buf)`: literal bytes or one byte buffer; the host
            // decides what "send" means -- here it only lands in the
            // outbox.
            "send" | "send_ext" => {
                let force_ext = name == "send_ext";
                let id = match &args[0] {
                    Value::Int(n) if (0..=0x1FF_FFFF).contains(n) => *n as u32,
                    other => {
                        return Err(VmError(format!(
                            "{name}: id {} out of range (0..0x1FFFFFFF)",
                            kind(other)
                        )));
                    }
                };
                let data = if args.len() == 2 && matches!(args[1], Value::Bytes(_)) {
                    // Single-buffer form: the buffer IS the payload. Up to
                    // 64 bytes; beyond 8 the core sends the frame as FD.
                    match &args[1] {
                        Value::Bytes(b) => {
                            let buf = b.lock().expect("buffer poisoned").clone();
                            if buf.len() > 64 {
                                return Err(VmError(format!(
                                    "{name}: payload up to 64 bytes, got {}",
                                    buf.len()
                                )));
                            }
                            buf
                        }
                        _ => unreachable!(),
                    }
                } else {
                    if args.len() - 1 > 8 {
                        return Err(VmError(format!(
                            "{name}: at most 8 data bytes for a classic frame"
                        )));
                    }
                    let mut data = Vec::with_capacity(args.len() - 1);
                    for b in &args[1..] {
                        // Floats truncate: a waveform value flows straight
                        // into the payload, `send(0x100, floor(ramp(...)))`
                        // and `send(0x100, ramp(...))` agree.
                        let n = match b {
                            Value::Int(n) => *n,
                            Value::Float(f) if f.is_finite() => f.trunc() as i64,
                            other => {
                                return Err(VmError(format!(
                                    "{name}: data byte must be 0..255, got {}",
                                    kind(other)
                                )));
                            }
                        };
                        if !(0..=255).contains(&n) {
                            return Err(VmError(format!(
                                "{name}: data byte must be 0..255, got {n}"
                            )));
                        }
                        data.push(n as u8);
                    }
                    data
                };
                self.outbox.push((id, force_ext, data, 0));
            }
            // `send_fd` / `send_fd_ext`: force CAN FD even when the payload
            // fits in 8 bytes. The optional third argument selects BRS; BRS
            // always implies FD.
            "send_fd" | "send_fd_ext" => {
                let force_ext = name == "send_fd_ext";
                if args.len() < 2 || args.len() > 3 {
                    return Err(VmError(format!("{name}: expected id, buffer[, brs]")));
                }
                let id = match &args[0] {
                    Value::Int(n) if (0..=0x1FF_FFFF).contains(n) => *n as u32,
                    other => {
                        return Err(VmError(format!(
                            "{name}: id {} out of range (0..0x1FFFFFFF)",
                            kind(other)
                        )));
                    }
                };
                let data = match &args[1] {
                    Value::Bytes(buffer) => buffer.lock().expect("buffer poisoned").clone(),
                    other => {
                        return Err(VmError(format!(
                            "{name}: payload must be a bytes() buffer, got {}",
                            kind(other)
                        )));
                    }
                };
                if data.len() > 64 {
                    return Err(VmError(format!(
                        "{name}: payload up to 64 bytes, got {}",
                        data.len()
                    )));
                }
                let brs = match args.get(2) {
                    None => false,
                    Some(Value::Bool(value)) => *value,
                    Some(other) => {
                        return Err(VmError(format!(
                            "{name}: brs must be true or false, got {}",
                            kind(other)
                        )));
                    }
                };
                let mut flags = super::CAN_SEND_FD;
                if brs {
                    flags |= super::CAN_SEND_BRS;
                }
                self.outbox.push((id, force_ext, data, flags));
            }
            // `send_frame(instance)`: hand the frame to the host, which
            // resolves its catalog path, encodes every written physical signal
            // and sends one frame (CAN on the wire, FR/ETH into the session).
            "send_frame" => {
                let Value::Frame(frame) = &args[0] else {
                    return Err(VmError(format!(
                        "send_frame needs a frame instance, got {}",
                        kind(&args[0])
                    )));
                };
                self.frame_outbox.push(frame.clone());
            }
            "someip_send" => {
                let ints: Vec<i64> = args[..6]
                    .iter()
                    .map(|arg| match arg {
                        Value::Int(value) => Ok(*value),
                        other => Err(VmError(format!(
                            "someip_send: expected int, got {}",
                            kind(other)
                        ))),
                    })
                    .collect::<Result<_, _>>()?;
                let payload = match &args[6] {
                    Value::Bytes(bytes) => bytes.lock().expect("buffer poisoned").clone(),
                    Value::Array(values) => values
                        .lock()
                        .expect("array poisoned")
                        .iter()
                        .map(|value| match value {
                            Value::Int(n) => Ok(*n as u8),
                            Value::Float(f) if f.is_finite() => Ok(f.trunc() as u8),
                            other => Err(VmError(format!(
                                "someip_send: payload element must be a byte, got {}",
                                kind(other)
                            ))),
                        })
                        .collect::<Result<Vec<u8>, _>>()?,
                    other => {
                        return Err(VmError(format!(
                            "someip_send: payload must be bytes() or array(), got {}",
                            kind(other)
                        )));
                    }
                };
                let bus = u8::try_from(ints[0])
                    .map_err(|_| VmError("someip_send: bus out of range".into()))?;
                let service = u16::try_from(ints[1])
                    .map_err(|_| VmError("someip_send: service out of range".into()))?;
                let method = u16::try_from(ints[2])
                    .map_err(|_| VmError("someip_send: method out of range".into()))?;
                let client = u16::try_from(ints[3])
                    .map_err(|_| VmError("someip_send: client out of range".into()))?;
                let session = u16::try_from(ints[4])
                    .map_err(|_| VmError("someip_send: session out of range".into()))?;
                let message_type = u8::try_from(ints[5])
                    .map_err(|_| VmError("someip_send: type out of range".into()))?;
                self.someip_outbox.push(super::SomeIpSend {
                    bus,
                    service,
                    method,
                    client,
                    session,
                    message_type,
                    payload,
                });
            }
            "nm_timing" => {
                let mut values = Vec::new();
                for index in 0..4 {
                    match &args[index] {
                        Value::Int(value) if *value >= 0 => values.push(*value as u64),
                        other => {
                            return Err(VmError(format!(
                                "nm_timing: expected non-negative int, got {}",
                                kind(other)
                            )));
                        }
                    }
                }
                self.nm_timing_outbox.push(super::NmTiming {
                    repeat_ms: values[0],
                    ready_sleep_ms: values[1],
                    prepare_sleep_ms: values[2],
                    timeout_ms: values[3],
                });
            }
            "someip_reply" => {
                let ints: Vec<i64> = args[..3]
                    .iter()
                    .map(|arg| match arg {
                        Value::Int(value) => Ok(*value),
                        other => Err(VmError(format!(
                            "someip_reply: expected int, got {}",
                            kind(other)
                        ))),
                    })
                    .collect::<Result<_, _>>()?;
                let payload = match &args[3] {
                    Value::Bytes(bytes) => bytes.lock().expect("buffer poisoned").clone(),
                    Value::Array(values) => values
                        .lock()
                        .expect("array poisoned")
                        .iter()
                        .map(|value| match value {
                            Value::Int(n) => Ok(*n as u8),
                            Value::Float(f) if f.is_finite() => Ok(f.trunc() as u8),
                            other => Err(VmError(format!(
                                "someip_reply: payload element must be a byte, got {}",
                                kind(other)
                            ))),
                        })
                        .collect::<Result<Vec<u8>, _>>()?,
                    other => {
                        return Err(VmError(format!(
                            "someip_reply: payload must be bytes() or array(), got {}",
                            kind(other)
                        )));
                    }
                };
                self.someip_reply_outbox.push(super::SomeIpReply {
                    service: u16::try_from(ints[0])
                        .map_err(|_| VmError("someip_reply: service out of range".into()))?,
                    method: u16::try_from(ints[1])
                        .map_err(|_| VmError("someip_reply: method out of range".into()))?,
                    return_code: u8::try_from(ints[2])
                        .map_err(|_| VmError("someip_reply: return code out of range".into()))?,
                    payload,
                });
            }
            "someip_offer" => {
                let mut ints = Vec::new();
                for index in 0..6 {
                    match &args[index] {
                        Value::Int(value) => ints.push(*value),
                        other => {
                            return Err(VmError(format!(
                                "someip_offer: expected int, got {}",
                                kind(other)
                            )));
                        }
                    }
                }
                let bus = u8::try_from(ints[0])
                    .map_err(|_| VmError("someip_offer: bus out of range".into()))?;
                let service = u16::try_from(ints[1])
                    .map_err(|_| VmError("someip_offer: service out of range".into()))?;
                let instance = u16::try_from(ints[2])
                    .map_err(|_| VmError("someip_offer: instance out of range".into()))?;
                let ttl = u32::try_from(ints[3])
                    .map_err(|_| VmError("someip_offer: ttl out of range".into()))?;
                let major = u8::try_from(ints[4])
                    .map_err(|_| VmError("someip_offer: major out of range".into()))?;
                let minor = u32::try_from(ints[5])
                    .map_err(|_| VmError("someip_offer: minor out of range".into()))?;
                self.someip_offer_outbox.push(super::SomeIpOffer {
                    bus,
                    service,
                    instance,
                    major,
                    minor,
                    ttl,
                });
            }
            "someip_tcp_send" => {
                let Value::Str(host) = &args[0] else {
                    return Err(VmError("someip_tcp_send: host must be a string".into()));
                };
                let ints: Vec<i64> = args[1..7]
                    .iter()
                    .map(|arg| match arg {
                        Value::Int(value) => Ok(*value),
                        other => Err(VmError(format!(
                            "someip_tcp_send: expected int, got {}",
                            kind(other)
                        ))),
                    })
                    .collect::<Result<_, _>>()?;
                let payload = match &args[7] {
                    Value::Bytes(bytes) => bytes.lock().expect("buffer poisoned").clone(),
                    Value::Array(values) => values
                        .lock()
                        .expect("array poisoned")
                        .iter()
                        .map(|value| match value {
                            Value::Int(n) => Ok(*n as u8),
                            Value::Float(f) if f.is_finite() => Ok(f.trunc() as u8),
                            other => Err(VmError(format!(
                                "someip_tcp_send: payload element must be a byte, got {}",
                                kind(other)
                            ))),
                        })
                        .collect::<Result<Vec<u8>, _>>()?,
                    other => {
                        return Err(VmError(format!(
                            "someip_tcp_send: payload must be bytes() or array(), got {}",
                            kind(other)
                        )));
                    }
                };
                let port = u16::try_from(ints[0])
                    .map_err(|_| VmError("someip_tcp_send: port out of range".into()))?;
                let service = u16::try_from(ints[1])
                    .map_err(|_| VmError("someip_tcp_send: service out of range".into()))?;
                let method = u16::try_from(ints[2])
                    .map_err(|_| VmError("someip_tcp_send: method out of range".into()))?;
                let client = u16::try_from(ints[3])
                    .map_err(|_| VmError("someip_tcp_send: client out of range".into()))?;
                let session = u16::try_from(ints[4])
                    .map_err(|_| VmError("someip_tcp_send: session out of range".into()))?;
                let message_type = u8::try_from(ints[5])
                    .map_err(|_| VmError("someip_tcp_send: type out of range".into()))?;
                self.someip_tcp_outbox.push(super::SomeIpTcpSend {
                    host: host.clone(),
                    port,
                    service,
                    method,
                    client,
                    session,
                    message_type,
                    payload,
                });
            }
            // `fr_send(bus, slot, b0, ...)` or `fr_send(bus, slot, buf)`: the
            // FlexRay twin of `send`. Only the numbers and the payload's extent
            // are checked here -- how wide this slot is, and what its bytes mean,
            // belong to the cluster description, which only the host holds. The
            // host also decides *when* the row enters the session (at a step's
            // generator block, never inside the dispatch that queued it), which
            // is what keeps a script that answers its own frame to one round per
            // step.
            "fr_send" => {
                let (Value::Int(bus), Value::Int(slot)) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "fr_send(bus, slot, ...) needs two ints before the payload".into(),
                    ));
                };
                if !(0..=255).contains(bus) {
                    return Err(VmError(format!("fr_send: bus {bus} out of range (0..255)")));
                }
                if !(0..=65_535).contains(slot) {
                    return Err(VmError(format!(
                        "fr_send: slot {slot} out of range (0..65535)"
                    )));
                }
                let data = if args.len() == 3 && matches!(args[2], Value::Bytes(_)) {
                    // Single-buffer form: the buffer IS the payload.
                    let Value::Bytes(b) = &args[2] else {
                        unreachable!()
                    };
                    b.lock().expect("buffer poisoned").clone()
                } else {
                    let mut data = Vec::with_capacity(args.len() - 2);
                    for b in &args[2..] {
                        // Floats truncate, exactly as in `send`.
                        let n = match b {
                            Value::Int(n) => *n,
                            Value::Float(f) if f.is_finite() => f.trunc() as i64,
                            other => {
                                return Err(VmError(format!(
                                    "fr_send: data byte must be 0..255, got {}",
                                    kind(other)
                                )));
                            }
                        };
                        if !(0..=255).contains(&n) {
                            return Err(VmError(format!(
                                "fr_send: data byte must be 0..255, got {n}"
                            )));
                        }
                        data.push(n as u8);
                    }
                    data
                };
                if data.is_empty() {
                    return Err(VmError(format!(
                        "fr_send: FR{bus} slot {slot} needs a payload -- a FlexRay slot is \
                         as wide as its schedule says, so there is no empty frame to send"
                    )));
                }
                if data.len() > crate::generator::MAX_FR_PAYLOAD_LEN {
                    return Err(VmError(format!(
                        "fr_send: payload up to {} bytes, got {}",
                        crate::generator::MAX_FR_PAYLOAD_LEN,
                        data.len()
                    )));
                }
                self.fr_outbox.push((*bus as u8, *slot as u16, data));
            }
            // `set_fr_sig(bus, slot, "Name", value)`: write one signal into the
            // generator entry that owns this slot, encoded through the cluster
            // description -- the same two facts the ECU panel edits, from the
            // script. It changes what the slot *carries from now on*, not a frame
            // on the wire: an entry that is Off keeps its payload and sends
            // nothing until it is switched on.
            "set_fr_sig" => {
                let (Value::Int(bus), Value::Int(slot), Value::Str(sig), v) =
                    (&args[0], &args[1], &args[2], &args[3])
                else {
                    return Err(VmError(
                        "set_fr_sig(bus, slot, \"Name\", value) needs two ints, a string \
                         and a number"
                            .into(),
                    ));
                };
                if !(0..=255).contains(bus) {
                    return Err(VmError(format!(
                        "set_fr_sig: bus {bus} out of range (0..255)"
                    )));
                }
                if !(0..=65_535).contains(slot) {
                    return Err(VmError(format!(
                        "set_fr_sig: slot {slot} out of range (0..65535)"
                    )));
                }
                if sig.is_empty() {
                    return Err(VmError("set_fr_sig: signal name must not be empty".into()));
                }
                let v = match v {
                    Value::Float(f) if f.is_finite() => *f,
                    Value::Int(n) => *n as f64,
                    other => {
                        return Err(VmError(format!(
                            "set_fr_sig: value must be a number, got {}",
                            kind(other)
                        )));
                    }
                };
                self.fr_sig_sets
                    .push((*bus as u8, *slot as u16, sig.clone(), v));
            }
            "emit_value" => {
                // emit_value("Name", value): publishes one derived-signal
                // sample. The expression is the whole point -- the value
                // is whatever the script computed from `sig()` reads and
                // the math builtins, so a derived signal needs no
                // evaluator of its own.
                let (Value::Str(name), v) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "emit_value(\"Name\", value) needs a string and a number".into(),
                    ));
                };
                if name.is_empty() {
                    return Err(VmError("emit_value: signal name must not be empty".into()));
                }
                let v = match v {
                    Value::Float(f) if f.is_finite() => *f,
                    Value::Int(n) => *n as f64,
                    other => {
                        return Err(VmError(format!(
                            "emit_value: value must be a number, got {}",
                            kind(other)
                        )));
                    }
                };
                self.emitted.push((name.clone(), v));
            }
            "sys_get" => {
                // sys_get("ns::name"): reads the live system variable. An
                // undefined key reads nil -- the host reports unknown keys at
                // node start, so this only happens for a variable deleted
                // mid-run; `defined()` keeps the script explicit about it.
                let Value::Str(key) = &args[0] else {
                    return Err(VmError("sys_get(\"ns::name\") needs a string".into()));
                };
                match self.host_input.sysvars.get(key.as_str()) {
                    Some(value) => self.stack.push(Value::Float(*value)),
                    None => self.stack.push(Value::Nil),
                }
                return Ok(());
            }
            "sys_set" => {
                // sys_set("ns::name", v): queues a write. Clamping against
                // the definition's bounds happens on the bus, which owns
                // the registry.
                let (Value::Str(key), v) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "sys_set(\"ns::name\", value) needs a string and a number".into(),
                    ));
                };
                if key.is_empty() {
                    return Err(VmError("sys_set: variable key must not be empty".into()));
                }
                let v = match v {
                    Value::Float(f) if f.is_finite() => *f,
                    Value::Int(n) => *n as f64,
                    other => {
                        return Err(VmError(format!(
                            "sys_set: value must be a number, got {}",
                            kind(other)
                        )));
                    }
                };
                self.sys_sets.push((key.clone(), v));
            }
            // Small explicit text-file I/O for scripts: write/read interval
            // lists, reports and slice manifests without a bus dependency.
            "file_exists" => {
                let Value::Str(path) = &args[0] else {
                    return Err(VmError("file_exists(path) needs a string path".into()));
                };
                if path.is_empty() {
                    return Err(VmError("file_exists: path must not be empty".into()));
                }
                self.stack
                    .push(Value::Bool(std::path::Path::new(path).is_file()));
                return Ok(());
            }
            "file_read" => {
                let Value::Str(path) = &args[0] else {
                    return Err(VmError("file_read(path) needs a string path".into()));
                };
                if path.is_empty() {
                    return Err(VmError("file_read: path must not be empty".into()));
                }
                const MAX_READ: u64 = 16 * 1024 * 1024;
                match std::fs::metadata(path) {
                    Ok(meta) if meta.len() > MAX_READ => {
                        return Err(VmError(format!(
                            "file_read: {} is {} bytes (limit {MAX_READ})",
                            path,
                            meta.len()
                        )));
                    }
                    Ok(_) => {}
                    Err(error) => {
                        return Err(VmError(format!("file_read: {path}: {error}")));
                    }
                }
                let text = std::fs::read_to_string(path)
                    .map_err(|e| VmError(format!("file_read: {path}: {e}")))?;
                self.stack.push(Value::Str(text));
                return Ok(());
            }
            "file_write" | "file_append" => {
                let (Value::Str(path), Value::Str(text)) = (&args[0], &args[1]) else {
                    return Err(VmError(format!("{name}(path, text) needs two strings")));
                };
                if path.is_empty() {
                    return Err(VmError(format!("{name}: path must not be empty")));
                }
                const MAX_WRITE: usize = 16 * 1024 * 1024;
                if text.len() > MAX_WRITE {
                    return Err(VmError(format!(
                        "{name}: text is {} bytes (limit {MAX_WRITE})",
                        text.len()
                    )));
                }
                let written = if name == "file_write" {
                    std::fs::write(path, text.as_bytes()).map(|_| text.len())
                } else {
                    std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)
                        .and_then(|mut file| {
                            use std::io::Write;
                            file.write_all(text.as_bytes())?;
                            Ok(text.len())
                        })
                };
                let written = written.map_err(|e| VmError(format!("{name}: {path}: {e}")))?;
                self.stack.push(Value::Int(written as i64));
                return Ok(());
            }
            "slice_log" => {
                let (Value::Str(source), Value::Str(out), raw_from, raw_to) =
                    (&args[0], &args[1], &args[2], &args[3])
                else {
                    return Err(VmError(
                        "slice_log(source, out, from_s, to_s) needs two strings and two numbers"
                            .into(),
                    ));
                };
                if source.is_empty() || out.is_empty() {
                    return Err(VmError(
                        "slice_log: source and output paths must not be empty".into(),
                    ));
                }
                let second_to_us = |value: &Value, which: &str| -> Result<u64, VmError> {
                    let Some(seconds) = Self::number(value) else {
                        return Err(VmError(format!("slice_log: {which} must be a number")));
                    };
                    if !seconds.is_finite() || seconds < 0.0 || seconds > 1.0e12 {
                        return Err(VmError(format!(
                            "slice_log: {which} must be a finite non-negative number of seconds"
                        )));
                    }
                    Ok((seconds * 1_000_000.0).round() as u64)
                };
                let from_us = second_to_us(raw_from, "from_s")?;
                let to_us = second_to_us(raw_to, "to_s")?;
                if to_us < from_us {
                    return Err(VmError("slice_log: to_s must not precede from_s".into()));
                }
                let reuse = self
                    .slice_index
                    .as_ref()
                    .is_some_and(|(path, _)| path == source);
                if !reuse {
                    let index = crate::log::time_index::LogTimeIndex::build(source)
                        .map_err(|e| VmError(format!("slice_log: {e}")))?;
                    self.slice_index = Some((source.clone(), index));
                }
                let index = &self.slice_index.as_ref().expect("slice index installed").1;
                let written = crate::log::time_index::slice_log_window(index, from_us, to_us, out)
                    .map_err(VmError)?;
                self.stack.push(Value::Int(written as i64));
                return Ok(());
            }
            // Stimulus math: floats in and out; `now()` reads the same
            // clock, so e.g. sin(now()) animates with the bus.
            "abs" | "floor" | "ceil" | "round" | "sin" | "cos" => {
                let x = as_float(&args[0]);
                if !is_num(&args[0]) {
                    return Err(VmError(format!(
                        "{name} needs a number, got {}",
                        kind(&args[0])
                    )));
                }
                let r = match name.as_str() {
                    "abs" => x.abs(),
                    "floor" => x.floor(),
                    "ceil" => x.ceil(),
                    "round" => x.round(),
                    "sin" => x.sin(),
                    _ => x.cos(),
                };
                self.stack.push(Value::Float(r));
                return Ok(());
            }
            "min" | "max" => {
                if !is_num(&args[0]) || !is_num(&args[1]) {
                    return Err(VmError(format!(
                        "{name} needs numbers, got {} and {}",
                        kind(&args[0]),
                        kind(&args[1])
                    )));
                }
                let (x, y) = (as_float(&args[0]), as_float(&args[1]));
                let r = if name == "min" { x.min(y) } else { x.max(y) };
                self.stack.push(Value::Float(r));
                return Ok(());
            }
            "clamp" => {
                // (v, lo, hi), in source order on the stack.
                if !is_num(&args[0]) || !is_num(&args[1]) || !is_num(&args[2]) {
                    return Err(VmError(format!(
                        "clamp needs numbers, got {}, {}, {}",
                        kind(&args[0]),
                        kind(&args[1]),
                        kind(&args[2])
                    )));
                }
                let (v, lo, hi) = (as_float(&args[0]), as_float(&args[1]), as_float(&args[2]));
                if hi < lo {
                    return Err(VmError(format!("clamp needs lo <= hi, got {lo}..{hi}")));
                }
                self.stack.push(Value::Float(v.clamp(lo, hi)));
                return Ok(());
            }
            "bytes" => {
                // bytes(n): a zero-filled byte buffer. Buffers carry
                // reference semantics -- the value pushed shares the
                // stored buffer.
                let Value::Int(n) = &args[0] else {
                    return Err(VmError("bytes(n) needs an int".into()));
                };
                if !(0..=65_536).contains(n) {
                    return Err(VmError(format!("bytes: size {n} out of 0..65536")));
                }
                self.stack
                    .push(Value::Bytes(std::sync::Arc::new(std::sync::Mutex::new(
                        vec![0u8; *n as usize],
                    ))));
                return Ok(());
            }
            "array" => {
                // array(n): a bounded, fixed-length array of full values
                // (nil-filled). Reference semantics like bytes; the fixed
                // length is the analyzable bound.
                let Value::Int(n) = &args[0] else {
                    return Err(VmError("array(n) needs an int".into()));
                };
                if !(0..=65_536).contains(n) {
                    return Err(VmError(format!("array: size {n} out of 0..65536")));
                }
                self.stack
                    .push(Value::Array(std::sync::Arc::new(std::sync::Mutex::new(
                        vec![Value::Nil; *n as usize],
                    ))));
                return Ok(());
            }
            // `defined(x)`: the explicit presence check for a read that may
            // not have produced a value yet. It tests any value, so the same
            // guard works for signals, derived lanes and sysvars.
            "defined" => {
                self.stack.push(Value::Bool(!matches!(args[0], Value::Nil)));
                return Ok(());
            }
            "len" => match &args[0] {
                Value::Bytes(b) => {
                    let n = b.lock().expect("buffer poisoned").len() as i64;
                    self.stack.push(Value::Int(n));
                    return Ok(());
                }
                Value::Array(a) => {
                    let n = a.lock().expect("array poisoned").len() as i64;
                    self.stack.push(Value::Int(n));
                    return Ok(());
                }
                Value::Str(s) => {
                    let n = s.chars().count() as i64;
                    self.stack.push(Value::Int(n));
                    return Ok(());
                }
                other => {
                    return Err(VmError(format!(
                        "len needs a buffer or string, got {}",
                        kind(other)
                    )));
                }
            },
            "set_period" => {
                // Timer control for the RUNNING `on timer` handler: the
                // node runtime applies queued ops after the run.
                let Value::Int(ms) = args[0] else {
                    return Err(VmError("set_period needs an int".into()));
                };
                if ms <= 0 {
                    return Err(VmError("set_period: period must be positive".into()));
                }
                self.timer_ops.push(TimerOp::SetPeriod(ms as u64));
            }
            "stop_timer" => {
                self.timer_ops.push(TimerOp::Stop);
            }
            "set_timer" => {
                // set_timer("name", ms): arms the named one-shot. It
                // fires once, `ms` from now, on `on timer "name"`;
                // arming again (even from that handler) restarts it.
                let (Value::Str(timer), Value::Int(ms)) = (&args[0], &args[1]) else {
                    return Err(VmError(
                        "set_timer(\"name\", ms) needs a string and an int".into(),
                    ));
                };
                if *ms <= 0 {
                    return Err(VmError("set_timer: delay must be positive".into()));
                }
                self.timer_ops.push(TimerOp::Arm {
                    name: timer.clone(),
                    ms: *ms as u64,
                });
            }
            "cancel_timer" => {
                let Value::Str(timer) = &args[0] else {
                    return Err(VmError("cancel_timer(\"name\") needs a string".into()));
                };
                self.timer_ops.push(TimerOp::Cancel {
                    name: timer.clone(),
                });
            }
            "frame_byte" => {
                let Value::Int(n) = args[0] else {
                    return Err(VmError("frame_byte needs an int index".into()));
                };
                let n = usize::try_from(n).unwrap_or(usize::MAX);
                match self.frame_bytes.get(n) {
                    Some(b) => self.stack.push(Value::Int(*b as i64)),
                    None => {
                        return Err(VmError(format!(
                            "frame_byte: index {n} outside 0..{}",
                            self.frame_bytes.len()
                        )));
                    }
                }
                return Ok(());
            }
            "frame_dlc" => {
                self.stack.push(Value::Int(self.frame_bytes.len() as i64));
                return Ok(());
            }
            "frame_id" => {
                // The triggering frame's own identifier: what a wildcard
                // `on message *` handler needs to filter or forward. In an
                // `on fr slot` handler it is the slot number -- the arrival
                // that woke the handler, addressed the way FlexRay addresses.
                self.stack.push(Value::Int(self.frame_id as i64));
                return Ok(());
            }
            "frame_bus" => {
                if !self.frame_present {
                    return Err(VmError(
                        "this.bus is only available inside a frame handler".into(),
                    ));
                }
                self.stack.push(Value::Int(i64::from(self.frame_bus)));
                return Ok(());
            }
            // `this.signal("Name")` / `this["Name"]`: the triggering frame's
            // own value. CAN reads the (id, name) table; a FlexRay arrival
            // reads its slot's table, which was decoded with that arrival's
            // frame layout.
            "frame_signal" => {
                let Value::Str(name) = &args[0] else {
                    return Err(VmError("this.signal needs a signal name".into()));
                };
                if !self.frame_present {
                    return Err(VmError(
                        "this.signal is only available inside a frame handler".into(),
                    ));
                }
                let name = name.clone();
                let value = if self.frame_is_fr {
                    u16::try_from(self.frame_id).ok().and_then(|slot| {
                        self.host_input
                            .fr_signals
                            .get(&(self.frame_bus, slot, name.clone()))
                            .copied()
                    })
                } else {
                    self.host_input
                        .signals
                        .get(&(self.frame_id, name.clone()))
                        .copied()
                };
                match value {
                    Some(v) => self.stack.push(Value::Float(v)),
                    None => {
                        let what = if self.frame_is_fr {
                            format!("FR{} slot {}", self.frame_bus, self.frame_id)
                        } else {
                            format!("0x{:X} on channel {}", self.frame_id, self.frame_bus)
                        };
                        return Err(VmError(format!(
                            "this.signal: the triggering frame ({what}) does not carry {name:?}"
                        )));
                    }
                }
                return Ok(());
            }
            "frame_can_id" => {
                if !self.frame_present || self.frame_is_fr {
                    return Err(VmError(
                        "this.id is a CAN frame id; use this.slot on FlexRay".into(),
                    ));
                }
                self.stack.push(Value::Int(i64::from(self.frame_id)));
                return Ok(());
            }
            "frame_slot" => {
                if !self.frame_present || !self.frame_is_fr {
                    return Err(VmError(
                        "this.slot is a FlexRay slot; use this.id on CAN".into(),
                    ));
                }
                self.stack.push(Value::Int(i64::from(self.frame_id)));
                return Ok(());
            }
            "frame_cycle" => {
                if !self.frame_present || !self.frame_is_fr {
                    return Err(VmError(
                        "this.cycle is the FlexRay communication cycle; it is not \
                         available on CAN"
                            .into(),
                    ));
                }
                self.stack.push(Value::Int(i64::from(self.fr_cycle)));
                return Ok(());
            }
            "node_bus" => {
                self.stack.push(Value::Int(i64::from(self.node_channel)));
                return Ok(());
            }
            "someip_service" => {
                self.stack.push(Value::Int(i64::from(self.someip_service)));
                return Ok(());
            }
            "someip_method" => {
                self.stack.push(Value::Int(i64::from(self.someip_method)));
                return Ok(());
            }
            "someip_client" => {
                self.stack.push(Value::Int(i64::from(self.someip_client)));
                return Ok(());
            }
            "someip_session" => {
                self.stack.push(Value::Int(i64::from(self.someip_session)));
                return Ok(());
            }
            "someip_return" => {
                self.stack.push(Value::Int(i64::from(self.someip_return)));
                return Ok(());
            }
            "someip_len" => {
                self.stack
                    .push(Value::Int(self.someip_payload.len() as i64));
                return Ok(());
            }
            "someip_byte" => {
                let Value::Int(index) = args[0] else {
                    return Err(VmError("someip_byte(index) needs an int".into()));
                };
                let byte = self
                    .someip_payload
                    .get(usize::try_from(index).unwrap_or(usize::MAX))
                    .copied()
                    .ok_or_else(|| VmError(format!("someip_byte: index {index} out of range")))?;
                self.stack.push(Value::Int(i64::from(byte)));
                return Ok(());
            }
            "fr_cycle" => {
                // The cycle number the FlexRay cluster carried on the frame
                // that woke this handler. Outside an `on fr slot` handler it
                // is 0, because there is no arrival to read it from.
                self.stack.push(Value::Int(self.fr_cycle as i64));
                return Ok(());
            }
            "random" => {
                let lo = as_float(&args[0]);
                let hi = as_float(&args[1]);
                if hi < lo {
                    return Err(VmError(format!("random needs lo <= hi, got {lo}..{hi}")));
                }
                // xorshift64: deterministic for a given call sequence, so
                // a stimulus stays reproducible run over run.
                self.rng ^= self.rng << 13;
                self.rng ^= self.rng >> 7;
                self.rng ^= self.rng << 17;
                let unit = (self.rng >> 11) as f64 / (1u64 << 53) as f64;
                self.stack.push(Value::Float(lo + unit * (hi - lo)));
                return Ok(());
            }
            "srand" => {
                let Value::Int(seed) = args[0] else {
                    return Err(VmError("srand needs an int".into()));
                };
                self.rng = seed as u64;
            }
            "ramp" | "triangle" | "square" | "counter" => {
                // Periodic shapes share one evaluator with the TX
                // generator, so a scripted wave matches a generator wave
                // sample for sample. Square is sim's two-slot step.
                let lo = as_float(&args[0]);
                let hi = as_float(&args[1]);
                let period = as_float(&args[2]);
                if period <= 0.0 {
                    return Err(VmError(format!("{name}: period must be positive")));
                }
                let kind = match name.as_str() {
                    "ramp" => SrcKind::Ramp,
                    "triangle" => SrcKind::Triangle,
                    "square" => SrcKind::Step,
                    _ => SrcKind::Counter,
                };
                let src = ValueSrc {
                    // A sub-microsecond period is meaningless on CAN; hold
                    // the sim fallback (one second) rather than zeroing.
                    period_us: (period * 1_000_000.0).round().max(1.0) as u64,
                    ..ValueSrc::new("wave", kind, lo, hi)
                };
                let t_us = (self.host_input.now_s.max(0.0) * 1_000_000.0) as u64;
                self.stack.push(Value::Float(eval_phys(&src, t_us)));
                return Ok(());
            }
            "sine_wave" => {
                // sine_wave(offset, amplitude, period_s): a sine centred
                // at `offset` with peak-to-peak `2 * amplitude`.
                let offset = as_float(&args[0]);
                let amplitude = as_float(&args[1]);
                let period = as_float(&args[2]);
                if period <= 0.0 {
                    return Err(VmError("sine_wave: period must be positive".into()));
                }
                let phase = (self.host_input.now_s % period) / period * std::f64::consts::TAU;
                self.stack
                    .push(Value::Float(offset + amplitude * phase.sin()));
                return Ok(());
            }
            // Bitwise operations: int-only, essential for CAN field
            // extraction and construction.
            "bit_and" | "bit_or" | "bit_xor" => {
                let (Value::Int(a), Value::Int(b)) = (&args[0], &args[1]) else {
                    return Err(VmError(format!("{name} needs two ints")));
                };
                let r = match name.as_str() {
                    "bit_and" => a & b,
                    "bit_or" => a | b,
                    _ => a ^ b,
                };
                self.stack.push(Value::Int(r));
                return Ok(());
            }
            "bit_not" => {
                let Value::Int(a) = args[0] else {
                    return Err(VmError("bit_not needs an int".into()));
                };
                self.stack.push(Value::Int(!a));
                return Ok(());
            }
            "bit_shl" | "bit_shr" => {
                let (Value::Int(a), Value::Int(n)) = (&args[0], &args[1]) else {
                    return Err(VmError(format!("{name} needs two ints")));
                };
                let (a, n) = (*a, *n as u32 % 64);
                let r = if name == "bit_shl" {
                    ((a as u64) << n) as i64
                } else {
                    ((a as u64) >> n) as i64
                };
                self.stack.push(Value::Int(r));
                return Ok(());
            }
            other => {
                // Not a builtin: the host's extension hook (external
                // simulation components, node-runtime functions) gets the
                // call next. Some(value) pushes the result, None means
                // the name is unknown to the host too.
                if let Some(f) = self.host_extern.as_mut() {
                    match f(other, &args).map_err(VmError)? {
                        Some(v) => {
                            self.stack.push(v);
                            return Ok(());
                        }
                        None => {
                            return Err(VmError(format!(
                                "host function '{other}' not implemented"
                            )));
                        }
                    }
                }
                return Err(VmError(format!("host function '{other}' not implemented")));
            }
        }
        self.stack.push(Value::Nil);
        Ok(())
    }
}

fn test_failure(
    kind: &str,
    message: String,
    expected: Option<f64>,
    actual: Option<f64>,
    tolerance: Option<f64>,
) -> crate::script::TestFailure {
    crate::script::TestFailure {
        kind: kind.to_string(),
        message,
        expected,
        actual,
        tolerance,
    }
}

fn default_test_failure() -> crate::script::TestFailure {
    crate::script::TestFailure {
        kind: "test".to_string(),
        message: "assertion failed".to_string(),
        expected: None,
        actual: None,
        tolerance: None,
    }
}

fn fmt_test_number(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value.is_infinite() {
        if value.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        }
    } else {
        format!("{value:?}")
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Nil => "nil",
        Value::Bool(_) => "bool",
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::Str(_) => "string",
        Value::Bytes(_) => "buffer",
        Value::Array(_) => "array",
        Value::Frame(_) => "frame",
    }
}

fn values_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        // Ints and floats compare across their types: 1 == 1.0.
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
            as_float(a) == as_float(b)
        }
        (Value::Bytes(x), Value::Bytes(y)) => {
            *x.lock().expect("buffer poisoned") == *y.lock().expect("buffer poisoned")
        }
        _ => a == b,
    }
}

enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

fn as_float(x: &Value) -> f64 {
    match x {
        Value::Int(n) => *n as f64,
        Value::Float(f) => *f,
        _ => f64::NAN,
    }
}

fn is_num(v: &Value) -> bool {
    matches!(v, Value::Int(_) | Value::Float(_))
}

/// One parsed `%...` conversion: `[flags][width][.prec]conv`.
#[derive(Debug, Default, Clone, Copy)]
struct FmtSpec {
    minus: bool,
    zero: bool,
    width: usize,
    prec: Option<usize>,
    conv: char,
}

/// Pads `body` per the width/flag half of the spec. Zero-padding applies
/// to numeric conversions only (after a minus sign, `printf`-style).
fn pad(spec: FmtSpec, body: String, numeric: bool) -> String {
    if body.chars().count() >= spec.width {
        return body;
    }
    let fill = spec.width - body.chars().count();
    if spec.minus {
        let mut s = body;
        s.push_str(&" ".repeat(fill));
        s
    } else if spec.zero && numeric {
        let (sign, digits) =
            body.split_at(body.chars().position(|c| c == '-' || c == '+').unwrap_or(0));
        let mut s = String::from(sign);
        s.push_str(&"0".repeat(fill));
        s.push_str(digits);
        s
    } else {
        let mut s = " ".repeat(fill);
        s.push_str(&body);
        s
    }
}

/// Renders one value under one conversion. `prec` defaults are the
/// `printf` ones (6 for floats); `g` maps to Rust's shortest round-trip
/// float display, which is what a CAN tool actually wants.
fn convert(spec: FmtSpec, v: &Value) -> Result<String, String> {
    let int_of = |v: &Value| -> Result<i64, String> {
        match v {
            Value::Int(n) => Ok(*n),
            Value::Float(f) if f.is_finite() => Ok(f.trunc() as i64),
            other => Err(format!(
                "format: %{} needs a number, got {}",
                spec.conv,
                kind(other)
            )),
        }
    };
    let float_of = |v: &Value| -> Result<f64, String> {
        match v {
            Value::Int(n) => Ok(*n as f64),
            Value::Float(f) if f.is_finite() => Ok(*f),
            other => Err(format!(
                "format: %{} needs a number, got {}",
                spec.conv,
                kind(other)
            )),
        }
    };
    let prec = spec.prec.unwrap_or(6);
    Ok(match spec.conv {
        'd' | 'i' | 'u' => pad(spec, int_of(v)?.to_string(), true),
        'x' => pad(spec, format!("{:x}", int_of(v)?), true),
        'X' => pad(spec, format!("{:X}", int_of(v)?), true),
        'f' | 'F' => pad(spec, format!("{:.*}", prec, float_of(v)?), true),
        'e' => pad(spec, format!("{:.*e}", prec, float_of(v)?), true),
        'E' => pad(
            spec,
            format!("{:.*e}", prec, float_of(v)?).to_uppercase(),
            true,
        ),
        'g' | 'G' => {
            let body = float_of(v)?.to_string();
            let body = if spec.conv == 'G' {
                body.to_uppercase()
            } else {
                body
            };
            pad(spec, body, true)
        }
        's' => {
            let mut body = v.to_string();
            if let Some(p) = spec.prec {
                body = body.chars().take(p).collect();
            }
            pad(spec, body, false)
        }
        other => return Err(format!("format: unknown conversion `%{other}'")),
    })
}

/// printf-style rendering: `%[flags][width][.prec][diufFeEgGsxX%%]`.
/// Literal text passes through; `%` consumes the next value in order.
fn render_format(fmt: &str, args: &[Value]) -> Result<String, String> {
    let chars: Vec<char> = fmt.chars().collect();
    let mut out = String::new();
    let mut next = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= chars.len() {
            return Err("format: trailing '%' with no conversion".into());
        }
        if chars[i] == '%' {
            out.push('%');
            i += 1;
            continue;
        }
        let mut spec = FmtSpec {
            conv: chars[i],
            ..Default::default()
        };
        // Flags.
        while i < chars.len() && (chars[i] == '-' || chars[i] == '0') {
            if chars[i] == '-' {
                spec.minus = true;
            } else {
                spec.zero = true;
            }
            i += 1;
        }
        // Width.
        while i < chars.len() && chars[i].is_ascii_digit() {
            if spec.width < 4096 {
                spec.width = spec.width * 10 + (chars[i] as usize - '0' as usize);
            }
            i += 1;
        }
        // Precision.
        if i < chars.len() && chars[i] == '.' {
            i += 1;
            let mut p = 0usize;
            while i < chars.len() && chars[i].is_ascii_digit() {
                if p < 130 {
                    p = p * 10 + (chars[i] as usize - '0' as usize);
                }
                i += 1;
            }
            spec.prec = Some(p);
        }
        // Conversion.
        if i >= chars.len() {
            return Err("format: trailing '%' with no conversion".into());
        }
        spec.conv = chars[i];
        i += 1;
        if spec.conv == '%' {
            out.push('%');
            continue;
        }
        let Some(v) = args.get(next) else {
            return Err(format!(
                "format: no value for conversion #{} (`%{}')",
                next + 1,
                spec.conv
            ));
        };
        next += 1;
        out.push_str(&convert(spec, v)?);
    }
    Ok(out)
}

fn arith(a: Value, b: Value, op: Arith) -> Result<Value, String> {
    use Value::{Float, Int};
    let sign = match op {
        Arith::Add => "+",
        Arith::Sub => "-",
        Arith::Mul => "*",
        Arith::Div => "/",
        Arith::Mod => "%",
    }; // String concatenation on '+' with either side a string: the other
    // value renders as it would in print, so log lines read naturally.
    if matches!(op, Arith::Add) && (matches!(a, Value::Str(_)) || matches!(b, Value::Str(_))) {
        let mut s = match a {
            Value::Str(x) => x,
            other => other.to_string(),
        };
        match b {
            Value::Str(y) => s.push_str(&y),
            other => s.push_str(&other.to_string()),
        }
        return Ok(Value::Str(s));
    }
    if !is_num(&a) || !is_num(&b) {
        return Err(format!(
            "cannot use {} in arithmetic ('{sign}')",
            if is_num(&a) { kind(&b) } else { kind(&a) }
        ));
    }
    if let (Int(x), Int(y)) = (&a, &b) {
        let r = match op {
            Arith::Add => x.checked_add(*y),
            Arith::Sub => x.checked_sub(*y),
            Arith::Mul => x.checked_mul(*y),
            Arith::Div => {
                if *y == 0 {
                    return Err("integer division by zero".into());
                }
                x.checked_div(*y)
            }
            Arith::Mod => {
                if *y == 0 {
                    return Err("integer modulo by zero".into());
                }
                x.checked_rem(*y)
            }
        };
        return r.map(Int).ok_or_else(|| "integer overflow".to_string());
    }
    let (x, y) = (as_float(&a), as_float(&b));
    let r = match op {
        Arith::Add => x + y,
        Arith::Sub => x - y,
        Arith::Mul => x * y,
        Arith::Div => x / y,
        Arith::Mod => x % y,
    };
    Ok(Float(r))
}

#[derive(Clone, Copy)]
enum BitOp {
    And,
    Or,
    Xor,
    Shl,
    Shr,
}

/// Pure integer bit arithmetic: no float promotion (a float operand is
/// an error, matching the fail-closed taste of the language), shifts
/// outside 0..64 are runtime errors rather than silent masks.
fn bitwise(a: Value, b: Value, op: BitOp) -> Result<Value, String> {
    use Value::Int;
    let (sign, name) = match op {
        BitOp::And => ("&", "bitwise and"),
        BitOp::Or => ("|", "bitwise or"),
        BitOp::Xor => ("^", "bitwise xor"),
        BitOp::Shl => ("<<", "shift left"),
        BitOp::Shr => (">>", "shift right"),
    };
    let (Value::Int(x), Value::Int(y)) = (&a, &b) else {
        let bad = if matches!(a, Value::Int(_)) { &b } else { &a };
        if is_num(bad) {
            return Err(format!(
                "{name} ('{sign}') needs two ints; floats do not promote"
            ));
        }
        return Err(format!("cannot use {} in '{sign}'", kind(bad)));
    };
    match op {
        BitOp::And => Ok(Int(x & y)),
        BitOp::Or => Ok(Int(x | y)),
        BitOp::Xor => Ok(Int(x ^ y)),
        BitOp::Shl => {
            let n = u32::try_from(*y).unwrap_or(u32::MAX);
            x.checked_shl(n)
                .map(Int)
                .ok_or_else(|| format!("shift left by {y} outside 0..64 or overflows"))
        }
        BitOp::Shr => {
            let n = u32::try_from(*y).unwrap_or(u32::MAX);
            x.checked_shr(n)
                .map(Int)
                .ok_or_else(|| format!("shift right by {y} outside 0..64"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::compile;
    use super::*;

    fn out(src: &str) -> Vec<String> {
        let script = compile(src).unwrap();
        let mut vm = super::Vm::new(script);
        vm.run()
            .unwrap_or_else(|e| panic!("script '{src}' failed: {e}"));
        vm.output
    }

    /// printf-style rendering: conversions, precision, width/zero/minus
    /// flags, and the literal `%%`.
    #[test]
    fn format_renders_printf_style() {
        let src = r#"
            print(format("%d %s %x %X", 42, "hi", 255, 255));
            print(format("%.2f km/h", 3.14159));
            print(format("[%05d] [%5d] [%-5d|]", 42, 7, 7));
            print(format("[%5s] [%.2s]", "abcdef", "abcdef"));
            print(format("100%% sure: %g", 2.5));
        "#;
        assert_eq!(
            out(src),
            vec![
                "42 hi ff FF",
                "3.14 km/h",
                "[00042] [    7] [7    |]",
                "[abcdef] [ab]",
                "100% sure: 2.5",
            ]
        );
    }

    /// A conversion without a value is a runtime error, not a silent
    /// empty field; unknown conversions are named.
    #[test]
    fn format_errors_name_the_problem() {
        let script = compile("print(format(\"%d %d\", 1));").unwrap();
        let mut vm = Vm::new(script);
        let err = vm.run().unwrap_err().to_string();
        assert!(err.contains("no value for conversion #2"), "{err}");

        let script = compile("print(format(\"%q\", 1));").unwrap();
        let mut vm = Vm::new(script);
        let err = vm.run().unwrap_err().to_string();
        assert!(err.contains("%q"), "{err}");
    }

    #[test]
    fn random_stays_in_range_and_srand_replays() {
        let src = "srand(42); print(random(0, 10)); print(random(0, 10));";
        let a = out(src);
        let b = out(src);
        assert_eq!(a, b, "same seed, same sequence");
        for v in &a {
            let x: f64 = v
                .parse()
                .unwrap_or_else(|e| panic!("random output '{v}' not numeric: {e}"));
            assert!(
                (0.0..=10.0).contains(&x),
                "random output {x} outside the range"
            );
        }
    }

    #[test]
    fn print_joins_arguments_with_spaces() {
        assert_eq!(out("print(\"a\", 1, 2.5, true);"), ["a 1 2.5 true"]);
    }

    #[test]
    fn stimulus_math_builtins_work_and_string_plus_concatenates() {
        assert_eq!(out("print(abs(0 - 2.5));"), ["2.5"]);
        assert_eq!(
            out("print(min(3, 1.5), max(3, 1.5));"),
            ["1.5 3.0"],
            "math builtins answer in floats"
        );
        // All math builtins answer in floats (the honest type for a
        // stimulus language; printing keeps the ".0").
        assert_eq!(
            out("print(floor(1.9), ceil(1.1), round(1.5));"),
            ["1.0 2.0 2.0"]
        );
        assert_eq!(out("print(clamp(3500, 0, 3000));"), ["3000.0"]);
        assert_eq!(out("print(\"rpm: \" + 1200);"), ["rpm: 1200"]);
        assert_eq!(out("print(1 + \" rpm\");"), ["1 rpm"]);
        assert_eq!(out("print(sin(0));"), ["0.0"]);
    }

    #[test]
    fn math_builtins_reject_non_numbers() {
        let script = compile("print(abs(\"x\"));").unwrap();
        let mut vm = Vm::new(script);
        let e = vm.run().unwrap_err();
        assert!(e.to_string().contains("number"), "{e}");
    }

    /// `emit_value` queues a named sample per call -- the arithmetic in
    /// the argument IS the derived-signal evaluator.
    #[test]
    fn emit_value_queues_named_samples() {
        let script = compile("emit_value(\"Speed\", 2 * 3.5); emit_value(\"Zero\", 0);").unwrap();
        let mut vm = Vm::new(script);
        vm.run().unwrap();
        assert_eq!(
            vm.emitted,
            vec![("Speed".to_string(), 7.0), ("Zero".to_string(), 0.0),]
        );
    }

    #[test]
    fn emit_value_rejects_an_empty_name_or_a_non_number() {
        let script = compile("emit_value(\"\", 1);").unwrap();
        let mut vm = Vm::new(script);
        assert!(vm.run().is_err(), "an empty name is a runtime error");

        let script = compile("emit_value(\"X\", \"no\");").unwrap();
        let mut vm = Vm::new(script);
        let e = vm.run().unwrap_err();
        assert!(e.to_string().contains("number"), "{e}");
    }

    /// `sys_get` reads the host-published variable table; an undefined
    /// key reads 0.0 (the host reports unknown keys at node start).
    #[test]
    fn sys_get_reads_the_host_table_and_reads_missing_as_nil() {
        let script = compile(
            r#"
                let a = sys_get("Demo::Speed");
                let b = sys_get("Demo::Missing");
                print(a, b, defined(a), defined(b));
            "#,
        )
        .unwrap();
        let mut vm = Vm::new(script);
        vm.host_input
            .sysvars
            .insert("Demo::Speed".to_string(), 42.5);
        vm.run().unwrap();
        assert_eq!(vm.output, ["42.5 nil true false"]);
    }

    /// `derived("Name")` reads the core's sampled math channels by definition
    /// name. Before the first sample it reads nil, like an unseen bus signal.
    #[test]
    fn derived_reads_the_core_sampled_lane_and_reads_missing_as_nil() {
        let script = compile(
            r#"
                let v = derived("Speed error");
                let missing = derived("Missing");
                print(v, missing, defined(v), defined(missing));
            "#,
        )
        .unwrap();
        let mut vm = Vm::new(script);
        vm.host_input
            .derived_signals
            .insert("Speed error".to_string(), 7.5);
        vm.run().unwrap();
        assert_eq!(vm.output, ["7.5 nil true false"]);
    }

    /// `sys_set` queues a write for the host; the queue drains like the
    /// `emit_value` one.
    #[test]
    fn sys_set_queues_a_write() {
        let script =
            compile("sys_set(\"Demo::Setpoint\", 12); sys_set(\"Demo::Rate\", 1.5);").unwrap();
        let mut vm = Vm::new(script);
        vm.run().unwrap();
        assert_eq!(
            vm.sys_sets,
            vec![
                ("Demo::Setpoint".to_string(), 12.0),
                ("Demo::Rate".to_string(), 1.5),
            ]
        );
    }

    #[test]
    fn sys_get_rejects_a_non_string_key() {
        let script = compile("sys_get(3);").unwrap();
        let mut vm = Vm::new(script);
        assert!(vm.run().is_err());
    }

    /// The periodic shapes must match the TX generator sample for
    /// sample: both evaluate through `sim::eval_phys`.
    #[test]
    fn periodic_waves_share_the_generator_evaluator() {
        let script = compile(
            "print(ramp(0, 100, 1)); \
             print(triangle(0, 100, 1)); \
             print(square(0, 100, 1)); \
             print(counter(0, 15, 1.6));",
        )
        .unwrap();
        let mut vm = Vm::new(script);
        vm.host_input.now_s = 0.25;
        vm.run().unwrap();
        assert_eq!(
            vm.output,
            ["25.0", "50.0", "0.0", "2.0"],
            "ramp rises, triangle peaks at half, square holds lo in the first half, counter is one step in"
        );
        // The sine builtin keeps its centred parameterisation.
        let script = compile("print(sine_wave(10, 5, 1));").unwrap();
        let mut vm = Vm::new(script);
        vm.host_input.now_s = 0.25;
        vm.run().unwrap();
        assert_eq!(vm.output, ["15.0"]);
    }

    #[test]
    fn waves_reject_a_non_positive_period() {
        for wave in ["ramp", "triangle", "square", "counter", "sine_wave"] {
            let src = format!("print({wave}(0, 100, 0));");
            let mut vm = Vm::new(compile(&src).unwrap());
            let e = vm.run().unwrap_err();
            assert!(e.to_string().contains("positive"), "{wave}: {e}");
        }
    }

    #[test]
    fn byte_buffers_are_reference_typed_and_indexable() {
        let src = r#"
            let buf = bytes(8);
            buf[0] = 0xAB;
            buf[7] = 255;
            print(buf[0], buf[7], len(buf));
            send(0x300, buf);
        "#;
        let script = compile(src).unwrap();
        let mut vm = Vm::new(script);
        vm.run().unwrap();
        assert_eq!(vm.output, ["171 255 8"]);
        assert_eq!(
            vm.outbox,
            [(0x300, false, vec![0xAB, 0, 0, 0, 0, 0, 0, 255], 0)],
            "the whole buffer goes out as the payload"
        );
    }

    #[test]
    fn buffer_indexing_bounds_are_checked() {
        let script = compile("let b = bytes(2); print(b[5]);").unwrap();
        let mut vm = Vm::new(script);
        let e = vm.run().unwrap_err();
        assert!(e.to_string().contains("outside"), "{e}");
    }

    #[test]
    fn buffers_passed_to_functions_share_their_contents() {
        let src = r#"
            let buf = bytes(2);
            fn poke() {
                buf[1] = 9;
            }
            poke();
            print(buf[0], buf[1]);
        "#;
        assert_eq!(out(src), ["0 9"]);
    }

    #[test]
    fn bounded_arrays_hold_full_values_with_reference_semantics() {
        let src = r#"
            let a = array(3);
            a[0] = 1.5;
            a[1] = "hi";
            a[2] = a[0] + 1;
            print(a[0], a[1], a[2], len(a));
            fn poke() {
                a[0] = 99;
            }
            poke();
            print(a[0]);
        "#;
        assert_eq!(
            out(src),
            ["1.5 hi 2.5 3", "99"],
            "floats and strings store as-is, and aliases see writes"
        );
    }

    #[test]
    fn array_indexing_bounds_are_checked() {
        let script = compile("let a = array(2); print(a[2]);").unwrap();
        let mut vm = Vm::new(script);
        let e = vm.run().unwrap_err();
        assert!(e.to_string().contains("outside"), "{e}");
    }

    #[test]
    fn locals_scopes_and_globals_interact() {
        let src = r#"
            let g = 10;
            fn f() {
                let g = 5;
                g = g + 1;
                return g;
            }
            print(f());
            print(g);
        "#;
        assert_eq!(out(src), ["6", "10"]);
    }

    #[test]
    fn nil_in_arithmetic_is_a_runtime_error() {
        let script = compile("fn f() { return; } print(f() + 1);").unwrap();
        let mut vm = super::Vm::new(script);
        let e = vm.run().unwrap_err();
        assert!(e.to_string().contains("nil"), "{e}");
    }

    /// `fr_send` takes a cluster index, a slot and a payload, and nothing else:
    /// how wide this slot is belongs to the cluster description, which the kernel
    /// never sees, so the only limits checked here are the numbers themselves and
    /// the 254-byte FlexRay payload ceiling. What the host does with the queue is
    /// the bus's business (see the app-level FlexRay script tests).
    /// A frame instance is a value: two variables made from one catalog frame
    /// carry independent physical fields, and `send_frame` queues a snapshot
    /// for the host to encode.
    #[test]
    fn frame_instances_hold_physical_fields_and_queue_snapshot() {
        let mut vm = Vm::new(
            compile(
                r#"
                let a = frame(CAN1.EngineStatus);
                let b = a;
                a.EngineSpeed = 1000;
                a.EngineTemp = 80;
                b.EngineSpeed = 2000;
                send_frame(a);
                send_frame(b);
                print(a.EngineSpeed);
                "#,
            )
            .unwrap(),
        );
        vm.run().unwrap();
        assert_eq!(vm.frame_outbox.len(), 2);
        assert_eq!(vm.frame_outbox[0].path, "CAN1.EngineStatus");
        assert_eq!(vm.frame_outbox[0].values["EngineSpeed"], 1000.0);
        assert_eq!(vm.frame_outbox[0].values["EngineTemp"], 80.0);
        assert_eq!(vm.frame_outbox[1].values["EngineSpeed"], 2000.0);
        assert_eq!(vm.output, ["1000.0"]);

        let mut vm = Vm::new(compile("send_frame(1);").unwrap());
        assert!(vm.run().unwrap_err().to_string().contains("frame instance"));
    }

    #[test]
    fn someip_tcp_send_queues_host_and_port() {
        let mut vm = Vm::new(
            compile(
                "let b = bytes(1); b[0] = 0x33; \
             someip_tcp_send(\"127.0.0.1\", 30501, 0x1234, 0x8001, 7, 1, 0x00, b);",
            )
            .unwrap(),
        );
        vm.run().unwrap();
        let send = &vm.someip_tcp_outbox[0];
        assert_eq!((send.host.as_str(), send.port), ("127.0.0.1", 30501));
        assert_eq!((send.service, send.method), (0x1234, 0x8001));
        assert_eq!(send.payload, [0x33]);
    }

    #[test]
    fn someip_handler_reads_event_context() {
        let script = compile(
            "on someip 0x1234 0x8001 { print(someip_client(), someip_session(), someip_len(), someip_byte(0)); }",
        )
        .unwrap();
        let mut vm = Vm::new(script);
        vm.someip_client = 7;
        vm.someip_session = 3;
        vm.someip_payload = vec![0xAA];
        vm.run_handler(1).unwrap();
        assert_eq!(vm.output, ["7 3 1 170"]);
    }

    #[test]
    fn nm_timing_queues_the_cp_timers() {
        let mut vm = Vm::new(compile("nm_timing(1000, 2000, 3000, 4000);").unwrap());
        vm.run().unwrap();
        let timing = vm.nm_timing_outbox[0];
        assert_eq!(timing.repeat_ms, 1000);
        assert_eq!(timing.ready_sleep_ms, 2000);
        assert_eq!(timing.prepare_sleep_ms, 3000);
        assert_eq!(timing.timeout_ms, 4000);
    }

    #[test]
    fn someip_reply_queues_the_auto_reply_payload() {
        let mut vm = Vm::new(
            compile(
                "let b = bytes(2); b[0] = 0x11; b[1] = 0x22; \
             someip_reply(0x1234, 0x8001, 0, b);",
            )
            .unwrap(),
        );
        vm.run().unwrap();
        let reply = &vm.someip_reply_outbox[0];
        assert_eq!((reply.service, reply.method), (0x1234, 0x8001));
        assert_eq!(reply.payload, [0x11, 0x22]);
    }

    #[test]
    fn someip_send_queues_the_service_address_and_payload() {
        let mut vm = Vm::new(
            compile(
                "let b = bytes(2); b[0] = 0x11; b[1] = 0x22; \
             someip_send(0, 0x1234, 0x8001, 7, 3, 0x02, b);",
            )
            .unwrap(),
        );
        vm.run().unwrap();
        assert_eq!(vm.someip_outbox.len(), 1);
        let send = &vm.someip_outbox[0];
        assert_eq!((send.service, send.method), (0x1234, 0x8001));
        assert_eq!((send.client, send.session, send.message_type), (7, 3, 2));
        assert_eq!(send.payload, [0x11, 0x22]);
    }

    #[test]
    fn fr_send_queues_the_slot_address_and_payload() {
        let mut vm = Vm::new(compile("fr_send(1, 20, 0x11, 0x22);").unwrap());
        vm.run().unwrap();
        assert_eq!(vm.fr_outbox, [(1, 20, vec![0x11, 0x22])]);

        // The buffer form is the long-payload shape: a FlexRay slot carries far
        // more than the eight bytes the literal form allows.
        let mut vm = Vm::new(compile("let b = bytes(16); fr_send(0, 5, b);").unwrap());
        vm.run().unwrap();
        assert_eq!(vm.fr_outbox[0].2.len(), 16, "the buffer IS the payload");

        for (src, want) in [
            ("fr_send(300, 5, 1);", "bus 300 out of range"),
            ("fr_send(0, 70000, 1);", "slot 70000 out of range"),
            ("fr_send(0, 5, 300);", "must be 0..255"),
            ("fr_send(\"a\", 5, 1);", "needs two ints"),
            // A zero-length slot frame is not a thing: refuse rather than send a
            // slot with no bytes behind it.
            ("let b = bytes(0); fr_send(0, 5, b);", "needs a payload"),
        ] {
            let mut vm = Vm::new(compile(src).unwrap());
            let e = vm.run().unwrap_err();
            assert!(e.to_string().contains(want), "{src}: {e}");
        }
        // The literal form is one to eight bytes; zero args after the address is
        // caught by the compiler's arity check, before any run.
        let e = compile("fr_send(0, 5);").expect_err("no payload compiles");
        assert!(e.to_string().contains("fr_send"), "{e}");
    }

    /// `FR0.Speed` is the host-resolved FlexRay read: the script carries
    /// the name, the node start maps it to a slot, and the value comes from
    /// the same per-slot table `fr_sig` reads.
    #[test]
    fn a_dotted_flexray_read_uses_the_host_slot_map() {
        let script = compile("print(FR0.Speed);").unwrap();
        assert_eq!(script.fr_named_refs, [(0, "Speed".to_string())]);
        let mut vm = Vm::new(script);
        vm.fr_named_slots.insert((0, "Speed".to_string()), 13);
        vm.host_input
            .fr_signals
            .insert((0, 13, "Speed".to_string()), 42.0);
        vm.run().unwrap();
        assert_eq!(vm.output, ["42.0"]);

        let mut vm = Vm::new(compile("print(FR0.Nope);").unwrap());
        let e = vm.run().unwrap_err().to_string();
        assert!(
            e.contains("unknown or ambiguous") && e.contains("fr_sig(0, slot"),
            "{e}"
        );
    }

    /// `ETH0.FrameA.Speed`: both names are checked against the ARXML at
    /// start; the runtime value comes from the same decoded flow table the
    /// observers use. An unseen signal reads nil.
    #[test]
    fn a_dotted_ethernet_read_uses_the_host_signal_table() {
        let script = compile("print(ETH1.FrameA.Speed);").unwrap();
        assert_eq!(
            script.eth_named_refs,
            [(1, "FrameA".to_string(), "Speed".to_string())]
        );
        let mut vm = Vm::new(script);
        vm.host_input
            .eth_signals
            .insert((1, "FrameA".to_string(), "Speed".to_string()), 7.5);
        vm.run().unwrap();
        assert_eq!(vm.output, ["7.5"]);

        let mut vm = Vm::new(compile("print(ETH0.FrameA[\"Vehicle Speed\"]);").unwrap());
        vm.run().unwrap();
        assert_eq!(vm.output, ["nil"]);
    }

    /// `set_fr_sig(路, 槽, "Name", 值)` queues the write for the host, which is
    /// where the description that says where the signal sits lives.
    #[test]
    fn set_fr_sig_queues_the_write() {
        let mut vm = Vm::new(compile("set_fr_sig(0, 13, \"CarSpeed\", 118);").unwrap());
        vm.run().unwrap();
        assert_eq!(
            vm.fr_sig_sets,
            [(0, 13, "CarSpeed".to_string(), 118.0)],
            "the int value arrives as a physical number"
        );

        for (src, want) in [
            ("set_fr_sig(0, 13, 5, 1);", "needs two ints"),
            ("set_fr_sig(0, 13, \"\", 1);", "must not be empty"),
            ("set_fr_sig(0, 13, \"N\", \"x\");", "must be a number"),
            ("set_fr_sig(300, 13, \"N\", 1);", "bus 300 out of range"),
        ] {
            let mut vm = Vm::new(compile(src).unwrap());
            let e = vm.run().unwrap_err();
            assert!(e.to_string().contains(want), "{src}: {e}");
        }
    }
    fn temp_script_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("roxy_can_script_{}_{}", std::process::id(), name))
    }

    fn quoted(path: &std::path::Path) -> String {
        path.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    }

    #[test]
    fn file_io_builtins_read_write_and_append_text() {
        let path = temp_script_path("file_io.txt");
        let _ = std::fs::remove_file(&path);
        let src = format!(
            r#"
            let p = "{}";
            print(file_exists(p));
            print(file_write(p, "alpha\n"));
            print(file_append(p, "beta\n"));
            print(file_exists(p));
            print(file_read(p));
        "#,
            quoted(&path)
        );
        let lines = out(&src);
        assert_eq!(lines.first().map(String::as_str), Some("false"));
        assert_eq!(lines.get(1).map(String::as_str), Some("6"));
        assert_eq!(lines.get(2).map(String::as_str), Some("5"));
        assert_eq!(lines.get(3).map(String::as_str), Some("true"));
        assert_eq!(lines.get(4).map(String::as_str), Some("alpha\nbeta\n"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn slice_log_builtin_writes_the_requested_interval() {
        use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};
        let source = temp_script_path("slice_source.asc");
        let output = temp_script_path("slice_out.asc");
        let _ = std::fs::remove_file(&source);
        let _ = std::fs::remove_file(&output);
        let source_text = source.to_string_lossy().into_owned();
        let mut writer = crate::log::AscWriter::new(&source_text).expect("create source ASC");
        for (t_us, byte) in [(0u64, 1u8), (200_000, 2), (800_000, 3)] {
            let mut frame = CanFrame {
                t_us,
                channel: 0,
                id: 0x100,
                extended: false,
                len: 1,
                data: [0; MAX_CAN_FD_LEN],
                dir: Direction::Rx,
                flags: FrameFlags::NONE,
            };
            frame.data[0] = byte;
            writer.write(&frame).expect("write source frame");
        }
        writer.finish().expect("finish source ASC");
        let src = format!(
            r#"print(slice_log("{}", "{}", 0.1, 0.5));"#,
            quoted(&source),
            quoted(&output)
        );
        let lines = out(&src);
        assert_eq!(
            lines,
            vec!["1"],
            "only the 200 ms frame is inside [0.1, 0.5] s"
        );
        let text = std::fs::read_to_string(&output).expect("slice output exists");
        let data_lines: Vec<&str> = text
            .lines()
            .filter(|line| line.contains(" Rx ") && line.contains("100"))
            .collect();
        assert_eq!(
            data_lines.len(),
            1,
            "only the in-range raw frame lands: {text}"
        );
        assert!(data_lines[0].contains("0.200000"), "{text}");
        assert!(data_lines[0].ends_with("02"), "{text}");
        let _ = std::fs::remove_file(&source);
        let _ = std::fs::remove_file(&output);
    }
}
