//! CAN Calibration Protocol (CCP 2.1) master and manual VALUE model.
//!
//! The core owns the protocol state machine; the UI only edits the value
//! definitions and issues high-level commands. Commands are sent as 8-byte
//! CRO frames on the configured CAN bus and replies are matched on the DTO
//! id. Timeouts/retries run on the bus clock so the core never blocks.

use std::collections::{BTreeMap, VecDeque};

use crate::can::frame::{CanFrame, Direction, FrameFlags, MAX_CAN_FD_LEN};

/// Standard CCP 2.1 command codes.
pub const CMD_CONNECT: u8 = 0x01;
pub const CMD_SET_MTA: u8 = 0x02;
pub const CMD_DNLOAD: u8 = 0x03;
pub const CMD_UPLOAD: u8 = 0x04;
pub const CMD_DISCONNECT: u8 = 0x07;
pub const CMD_SHORT_UP: u8 = 0x0F;
pub const CMD_EXCHANGE_ID: u8 = 0x17;
pub const CMD_GET_CCP_VERSION: u8 = 0x1B;

pub const PID_CRM: u8 = 0xFF;
pub const PID_EVENT: u8 = 0xFE;

const MAX_UPLOAD_CHUNK: usize = 5;
const SHORT_UP_LIMIT: usize = 4;
const MAX_QUEUED_JOBS: usize = 256;

fn default_cro() -> u32 {
    0x600
}
fn default_dto() -> u32 {
    0x700
}
fn default_station() -> u16 {
    1
}
fn default_timeout_ms() -> u32 {
    500
}
fn default_retries() -> u8 {
    2
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum CalibrationValueType {
    U8,
    I8,
    #[default]
    U16,
    I16,
    U32,
    I32,
    F32,
    F64,
}

impl CalibrationValueType {
    pub const ALL: [Self; 8] = [
        Self::U8,
        Self::I8,
        Self::U16,
        Self::I16,
        Self::U32,
        Self::I32,
        Self::F32,
        Self::F64,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::U8 => "U8",
            Self::I8 => "I8",
            Self::U16 => "U16",
            Self::I16 => "I16",
            Self::U32 => "U32",
            Self::I32 => "I32",
            Self::F32 => "F32",
            Self::F64 => "F64",
        }
    }

    pub const fn size(self) -> usize {
        match self {
            Self::U8 | Self::I8 => 1,
            Self::U16 | Self::I16 => 2,
            Self::U32 | Self::I32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    pub const fn is_integer(self) -> bool {
        !matches!(self, Self::F32 | Self::F64)
    }

    pub fn decode_raw(self, bytes: &[u8], order: ByteOrder) -> Result<f64, String> {
        if bytes.len() != self.size() {
            return Err(format!(
                "{} needs {} byte(s), got {}",
                self.label(),
                self.size(),
                bytes.len()
            ));
        }
        let mut buf = bytes.to_vec();
        if order == ByteOrder::Big {
            buf.reverse();
        }
        let raw = match self {
            Self::U8 => f64::from(buf[0]),
            Self::I8 => f64::from(buf[0] as i8),
            Self::U16 => f64::from(u16::from_le_bytes([buf[0], buf[1]])),
            Self::I16 => f64::from(i16::from_le_bytes([buf[0], buf[1]])),
            Self::U32 => f64::from(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
            Self::I32 => f64::from(i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
            Self::F32 => f64::from(f32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
            Self::F64 => f64::from_le_bytes([
                buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7],
            ]),
        };
        if raw.is_finite() {
            Ok(raw)
        } else {
            Err(format!("{} raw value is not finite", self.label()))
        }
    }

    pub fn encode_raw(self, raw: f64, order: ByteOrder) -> Result<Vec<u8>, String> {
        if !raw.is_finite() {
            return Err("raw value must be a finite number".to_string());
        }
        let mut out = if self.is_integer() {
            let rounded = raw.round();
            if (raw - rounded).abs() > 1e-9 {
                return Err(format!(
                    "raw value for {} must be a whole number",
                    self.label()
                ));
            }
            match self {
                Self::U8 => {
                    if !(0.0..=255.0).contains(&rounded) {
                        return Err("raw value out of range for U8 (0..255)".to_string());
                    }
                    vec![rounded as u8]
                }
                Self::I8 => {
                    if !(-128.0..=127.0).contains(&rounded) {
                        return Err("raw value out of range for I8 (-128..127)".to_string());
                    }
                    vec![(rounded as i8) as u8]
                }
                Self::U16 => {
                    if !(0.0..=65535.0).contains(&rounded) {
                        return Err("raw value out of range for U16 (0..65535)".to_string());
                    }
                    (rounded as u16).to_le_bytes().to_vec()
                }
                Self::I16 => {
                    if !(-32768.0..=32767.0).contains(&rounded) {
                        return Err("raw value out of range for I16 (-32768..32767)".to_string());
                    }
                    (rounded as i16).to_le_bytes().to_vec()
                }
                Self::U32 => {
                    if !(0.0..=4_294_967_295.0).contains(&rounded) {
                        return Err("raw value out of range for U32 (0..4294967295)".to_string());
                    }
                    (rounded as u32).to_le_bytes().to_vec()
                }
                Self::I32 => {
                    if !(-2_147_483_648.0..=2_147_483_647.0).contains(&rounded) {
                        return Err(
                            "raw value out of range for I32 (-2147483648..2147483647)".to_string()
                        );
                    }
                    (rounded as i32).to_le_bytes().to_vec()
                }
                Self::F32 | Self::F64 => unreachable!(),
            }
        } else {
            match self {
                Self::F32 => (raw as f32).to_le_bytes().to_vec(),
                Self::F64 => raw.to_le_bytes().to_vec(),
                _ => unreachable!(),
            }
        };
        if order == ByteOrder::Big {
            out.reverse();
        }
        Ok(out)
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum ByteOrder {
    Little,
    #[default]
    Big,
}

impl ByteOrder {
    pub const ALL: [Self; 2] = [Self::Little, Self::Big];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Little => "LE",
            Self::Big => "BE",
        }
    }
}

pub fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "nan".to_string();
    }
    let mut text = format!("{value:.6}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" { "0".to_string() } else { text }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalibrationValueDef {
    pub id: u32,
    pub name: String,
    pub address: u32,
    pub value_type: CalibrationValueType,
    pub endian: ByteOrder,
    pub factor: f64,
    pub offset: f64,
    pub unit: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub read_only: bool,
}

impl CalibrationValueDef {
    pub fn size(&self) -> usize {
        self.value_type.size()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("value name cannot be empty".to_string());
        }
        if !self.factor.is_finite() || self.factor == 0.0 {
            return Err(format!(
                "{}: factor must be a finite non-zero number",
                self.name
            ));
        }
        if !self.offset.is_finite() {
            return Err(format!("{}: offset must be a finite number", self.name));
        }
        if let Some(min) = self.min
            && !min.is_finite()
        {
            return Err(format!("{}: minimum must be finite", self.name));
        }
        if let Some(max) = self.max
            && !max.is_finite()
        {
            return Err(format!("{}: maximum must be finite", self.name));
        }
        if let (Some(min), Some(max)) = (self.min, self.max)
            && min > max
        {
            return Err(format!("{}: minimum exceeds maximum", self.name));
        }
        Ok(())
    }

    pub fn physical_from_raw(&self, raw: f64) -> f64 {
        raw * self.factor + self.offset
    }

    pub fn raw_from_physical(&self, physical: f64) -> Result<f64, String> {
        if !physical.is_finite() {
            return Err("physical value must be a finite number".to_string());
        }
        if let Some(min) = self.min
            && physical < min
        {
            return Err(format!(
                "{}: physical value {} is below minimum {}",
                self.name,
                format_number(physical),
                format_number(min)
            ));
        }
        if let Some(max) = self.max
            && physical > max
        {
            return Err(format!(
                "{}: physical value {} is above maximum {}",
                self.name,
                format_number(physical),
                format_number(max)
            ));
        }
        Ok((physical - self.offset) / self.factor)
    }

    pub fn decode_physical(&self, bytes: &[u8]) -> Result<f64, String> {
        let raw = self.value_type.decode_raw(bytes, self.endian)?;
        Ok(self.physical_from_raw(raw))
    }

    pub fn encode_raw(&self, raw: f64) -> Result<Vec<u8>, String> {
        self.value_type.encode_raw(raw, self.endian)
    }

    pub fn encode_physical(&self, physical: f64) -> Result<Vec<u8>, String> {
        let raw = self.raw_from_physical(physical)?;
        self.value_type.encode_raw(raw, self.endian)
    }

    pub fn format_raw(&self, bytes: &[u8]) -> Result<String, String> {
        let raw = self.value_type.decode_raw(bytes, self.endian)?;
        if self.value_type.is_integer() {
            Ok(format!("{raw:.0}"))
        } else {
            Ok(format_number(raw))
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CalibrationConfig {
    pub bus: u8,
    pub cro_id: u32,
    pub dto_id: u32,
    pub station_address: u16,
    pub timeout_ms: u32,
    pub retries: u8,
    pub values: Vec<CalibrationValueDef>,
}

impl Default for CalibrationConfig {
    fn default() -> Self {
        Self {
            bus: 0,
            cro_id: default_cro(),
            dto_id: default_dto(),
            station_address: default_station(),
            timeout_ms: default_timeout_ms(),
            retries: default_retries(),
            values: Vec::new(),
        }
    }
}

impl CalibrationConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.cro_id > 0x1fff_ffff || self.dto_id > 0x1fff_ffff {
            return Err("CCP CAN ids stop at 0x1FFFFFFF".to_string());
        }
        if self.cro_id == self.dto_id {
            return Err("CRO and DTO ids must differ".to_string());
        }
        if !(1..=60_000).contains(&self.timeout_ms) {
            return Err("timeout must be 1..60000 ms".to_string());
        }
        let mut ids = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for value in &self.values {
            if !ids.insert(value.id) {
                return Err(format!("duplicate VALUE id {}", value.id));
            }
            let lower = value.name.trim().to_ascii_lowercase();
            if !names.insert(lower.clone()) {
                return Err(format!("duplicate VALUE name \"{}\"", value.name.trim()));
            }
            value.validate()?;
        }
        Ok(())
    }
}

/// One row in the Calibration panel and its live values.
#[derive(Clone, Debug, Default)]
pub struct CalibrationValueView {
    pub def: CalibrationValueDef,
    pub raw: Option<Vec<u8>>,
    pub raw_text: Option<String>,
    pub physical: Option<f64>,
    pub baseline: Option<Vec<u8>>,
    pub baseline_text: Option<String>,
    pub baseline_physical: Option<f64>,
    pub modified: bool,
    pub busy: bool,
    pub error: String,
}

/// Read-only snapshot of the CCP runtime for the UI.
#[derive(Clone, Debug, Default)]
pub struct CalibrationView {
    pub config: CalibrationConfig,
    pub connected: bool,
    pub connecting: bool,
    pub status: String,
    pub error: String,
    pub config_error: String,
    /// Last completed protocol operation (positive ACK confirmation), or
    /// empty after a failure so the inline error line stands alone.
    pub operation_result: String,
    pub operation_rev: u64,
    #[allow(dead_code)]
    pub version: Option<(u8, u8)>,
    #[allow(dead_code)]
    pub ecu_id: String,
    pub values: Vec<CalibrationValueView>,
    pub pending: usize,
}

impl CalibrationView {
    pub fn connection_label(&self) -> String {
        if self.connecting {
            "Connecting…".to_string()
        } else if self.status.is_empty() {
            "Disconnected".to_string()
        } else {
            self.status.clone()
        }
    }
}

#[derive(Clone, Debug, Default)]
struct ValueState {
    current: Option<Vec<u8>>,
    baseline: Option<Vec<u8>>,
    error: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplyKind {
    Ack,
    Version,
    ExchangeId,
    Upload {
        value_id: u32,
        offset: usize,
        len: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Step {
    code: u8,
    params: [u8; 6],
    reply: ReplyKind,
}

#[derive(Clone, Debug)]
enum JobKind {
    Connect,
    GetVersion,
    ExchangeId,
    Disconnect,
    Read { value_id: u32 },
    Write { value_id: u32, expected: Vec<u8> },
}

impl JobKind {
    fn value_id(&self) -> Option<u32> {
        match self {
            Self::Read { value_id } | Self::Write { value_id, .. } => Some(*value_id),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
struct Job {
    kind: JobKind,
    steps: VecDeque<Step>,
    read: Vec<u8>,
    allow_short_up: bool,
    version: Option<(u8, u8)>,
    ecu_id: String,
}

struct Active {
    job: Job,
    step: Step,
    frame: [u8; 8],
    ctr: u8,
    sent_at_us: u64,
    retries_left: u8,
    timeout_us: u64,
}

pub struct CcpRuntime {
    config: CalibrationConfig,
    states: Vec<ValueState>,
    connected: bool,
    connecting: bool,
    version: Option<(u8, u8)>,
    ecu_id: String,
    error: String,
    config_error: String,
    status: String,
    operation_result: String,
    operation_rev: u64,
    ctr: u8,
    jobs: VecDeque<Job>,
    active: Option<Active>,
    ready: Vec<[u8; 8]>,
}

impl Default for CcpRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl CcpRuntime {
    pub fn new() -> Self {
        let config = CalibrationConfig::default();
        Self {
            states: vec![ValueState::default(); config.values.len()],
            config,
            connected: false,
            connecting: false,
            version: None,
            ecu_id: String::new(),
            error: String::new(),
            config_error: String::new(),
            status: "Disconnected".to_string(),
            operation_result: String::new(),
            operation_rev: 0,
            ctr: 0,
            jobs: VecDeque::new(),
            active: None,
            ready: Vec::new(),
        }
    }

    pub fn dto_id(&self) -> u32 {
        self.config.dto_id
    }

    pub fn set_config(
        &mut self,
        config: CalibrationConfig,
        baselines: BTreeMap<u32, Vec<u8>>,
        current: BTreeMap<u32, Vec<u8>>,
    ) {
        let connection_changed = self.config.bus != config.bus
            || self.config.cro_id != config.cro_id
            || self.config.dto_id != config.dto_id
            || self.config.station_address != config.station_address
            || self.config.timeout_ms != config.timeout_ms
            || self.config.retries != config.retries;
        if connection_changed {
            self.abort_connection();
            self.error.clear();
        }
        let old_states: BTreeMap<u32, ValueState> = std::mem::take(&mut self.states)
            .into_iter()
            .zip(self.config.values.iter().map(|def| def.id))
            .map(|(state, id)| (id, state))
            .collect();
        let mut states = Vec::with_capacity(config.values.len());
        for def in &config.values {
            let mut state = old_states.get(&def.id).cloned().unwrap_or_default();
            state.baseline = baselines.get(&def.id).cloned();
            state.current = current.get(&def.id).cloned();
            state.error.clear();
            states.push(state);
        }
        self.config = config;
        self.states = states;
        let previous_config_error = std::mem::take(&mut self.config_error);
        self.config_error = self.config.validate().err().unwrap_or_default();
        if !self.config_error.is_empty() {
            self.error = self.config_error.clone();
        } else if !previous_config_error.is_empty() && self.error == previous_config_error {
            self.error.clear();
        }
    }

    fn abort_connection(&mut self) {
        self.jobs.clear();
        self.active = None;
        self.ready.clear();
        self.connected = false;
        self.connecting = false;
        self.version = None;
        self.ecu_id.clear();
        self.status = "Disconnected".to_string();
        self.operation_result.clear();
    }

    fn report_operation(&mut self, text: impl Into<String>) {
        self.operation_result = text.into();
        self.operation_rev = self.operation_rev.wrapping_add(1);
    }

    /// Record a command-level error next to a specific VALUE or on the
    /// connection bar when `id` is `None`.
    pub fn report_error(&mut self, id: Option<u32>, message: String) {
        if let Some(id) = id
            && let Some(index) = self.value_index(id)
        {
            self.states[index].error = message;
        } else {
            self.error = message;
        }
    }

    /// Drop an active session and queued work without touching value data.
    pub fn abort_run(&mut self) {
        self.abort_connection();
        self.error.clear();
        for state in &mut self.states {
            state.error.clear();
        }
        self.report_operation(String::new());
    }

    pub fn next_deadline(&self, sim_us: u64) -> Option<u64> {
        if let Some(active) = &self.active {
            Some(active.sent_at_us.saturating_add(active.timeout_us))
        } else if !self.jobs.is_empty() || !self.ready.is_empty() {
            Some(sim_us)
        } else {
            None
        }
    }

    pub fn connect(&mut self, can_count: usize) -> Result<(), String> {
        self.require_valid_config()?;
        if self.config.bus as usize >= can_count {
            return Err(format!(
                "CAN channel {} does not exist",
                self.config.bus + 1
            ));
        }
        self.abort_connection();
        self.error.clear();
        for state in &mut self.states {
            state.error.clear();
        }
        self.connecting = true;
        self.status = "Connecting…".to_string();
        self.push_job(Job {
            kind: JobKind::Connect,
            steps: VecDeque::from([Step {
                code: CMD_CONNECT,
                params: [
                    (self.config.station_address & 0xFF) as u8,
                    (self.config.station_address >> 8) as u8,
                    0,
                    0,
                    0,
                    0,
                ],
                reply: ReplyKind::Ack,
            }]),
            read: Vec::new(),
            allow_short_up: false,
            version: None,
            ecu_id: String::new(),
        })?;
        self.push_job(Job {
            kind: JobKind::GetVersion,
            steps: VecDeque::from([Step {
                code: CMD_GET_CCP_VERSION,
                params: [2, 1, 0, 0, 0, 0],
                reply: ReplyKind::Version,
            }]),
            read: Vec::new(),
            allow_short_up: false,
            version: None,
            ecu_id: String::new(),
        })?;
        self.push_job(Job {
            kind: JobKind::ExchangeId,
            steps: VecDeque::from([Step {
                code: CMD_EXCHANGE_ID,
                params: [0; 6],
                reply: ReplyKind::ExchangeId,
            }]),
            read: Vec::new(),
            allow_short_up: false,
            version: None,
            ecu_id: String::new(),
        })?;
        Ok(())
    }

    pub fn disconnect(&mut self) {
        self.jobs.clear();
        self.active = None;
        self.ready.clear();
        let was_connected = self.connected || self.connecting;
        self.connected = false;
        self.connecting = false;
        self.version = None;
        self.ecu_id.clear();
        self.status = "Disconnected".to_string();
        self.error.clear();
        if was_connected {
            let _ = self.push_job(Job {
                kind: JobKind::Disconnect,
                steps: VecDeque::from([Step {
                    code: CMD_DISCONNECT,
                    params: [0; 6],
                    reply: ReplyKind::Ack,
                }]),
                read: Vec::new(),
                allow_short_up: false,
                version: None,
                ecu_id: String::new(),
            });
        }
    }

    pub fn read_all(&mut self) -> Result<(), String> {
        self.enqueue_read(None)
    }

    pub fn read_value(&mut self, id: u32) -> Result<(), String> {
        self.enqueue_read(Some(id))
    }

    fn enqueue_read(&mut self, id: Option<u32>) -> Result<(), String> {
        self.require_connected()?;
        let ids: Vec<u32> = match id {
            Some(id) => {
                if self.value_index(id).is_none() {
                    return Err(format!("VALUE id {id} not found"));
                }
                vec![id]
            }
            None => {
                if self.config.values.is_empty() {
                    return Err("add a VALUE definition first".to_string());
                }
                self.config.values.iter().map(|def| def.id).collect()
            }
        };
        for id in ids {
            let def = self
                .def_of(id)
                .ok_or_else(|| format!("VALUE id {id} not found"))?;
            let size = def.size();
            let (steps, allow_short_up) = self.read_steps(&def, id);
            let index = self
                .value_index(id)
                .ok_or_else(|| format!("VALUE id {id} not found"))?;
            self.states[index].error.clear();
            self.push_job(Job {
                kind: JobKind::Read { value_id: id },
                steps,
                read: vec![0u8; size],
                allow_short_up,
                version: None,
                ecu_id: String::new(),
            })?;
        }
        self.error.clear();
        Ok(())
    }

    pub fn write_raw(&mut self, id: u32, raw: f64) -> Result<(), String> {
        let def = self
            .def_of(id)
            .ok_or_else(|| format!("VALUE id {id} not found"))?;
        if def.read_only {
            return Err(format!("{} is read-only", def.name));
        }
        let data = def.encode_raw(raw)?;
        self.enqueue_write(id, data)
    }

    pub fn write_physical(&mut self, id: u32, physical: f64) -> Result<(), String> {
        let def = self
            .def_of(id)
            .ok_or_else(|| format!("VALUE id {id} not found"))?;
        if def.read_only {
            return Err(format!("{} is read-only", def.name));
        }
        let data = def.encode_physical(physical)?;
        self.enqueue_write(id, data)
    }

    pub fn restore(&mut self, ids: &[u32]) -> Result<(), String> {
        self.require_connected()?;
        let targets: Vec<u32> = if ids.is_empty() {
            self.config
                .values
                .iter()
                .filter(|def| !def.read_only)
                .filter(|def| {
                    self.value_index(def.id)
                        .and_then(|index| self.states[index].baseline.as_ref())
                        .is_some()
                })
                .map(|def| def.id)
                .collect()
        } else {
            let mut out = Vec::new();
            for &id in ids {
                let def = self
                    .def_of(id)
                    .ok_or_else(|| format!("VALUE id {id} not found"))?;
                if def.read_only {
                    return Err(format!("{} is read-only", def.name));
                }
                let index = self.value_index(id).unwrap();
                if self.states[index].baseline.is_none() {
                    return Err(format!("{} has no saved baseline; read it first", def.name));
                }
                out.push(id);
            }
            out
        };
        if targets.is_empty() {
            return Err("no saved baselines to restore".to_string());
        }
        for id in targets {
            let def = self.def_of(id).unwrap();
            let baseline = self.states[self.value_index(id).unwrap()]
                .baseline
                .clone()
                .ok_or_else(|| format!("{} has no saved baseline", def.name))?;
            if baseline.len() != def.size() {
                return Err(format!(
                    "{}: saved baseline has {} byte(s), expected {}",
                    def.name,
                    baseline.len(),
                    def.size()
                ));
            }
            self.enqueue_write(id, baseline)?;
        }
        self.error.clear();
        Ok(())
    }

    fn enqueue_write(&mut self, id: u32, data: Vec<u8>) -> Result<(), String> {
        self.require_connected()?;
        let def = self
            .def_of(id)
            .ok_or_else(|| format!("VALUE id {id} not found"))?;
        if data.len() != def.size() {
            return Err(format!(
                "{} needs {} byte(s), got {}",
                def.name,
                def.size(),
                data.len()
            ));
        }
        let (write_steps, allow_short_up) = self.write_steps(&def, id, &data)?;
        let mut steps = write_steps;
        let (read_steps, _) = self.read_steps(&def, id);
        steps.extend(read_steps);
        let index = self.value_index(id).unwrap();
        self.states[index].error.clear();
        self.push_job(Job {
            kind: JobKind::Write {
                value_id: id,
                expected: data,
            },
            steps,
            read: vec![0u8; def.size()],
            allow_short_up,
            version: None,
            ecu_id: String::new(),
        })?;
        self.error.clear();
        Ok(())
    }

    fn require_valid_config(&mut self) -> Result<(), String> {
        if let Err(error) = self.config.validate() {
            self.config_error = error.clone();
            self.error = error.clone();
            return Err(error);
        }
        self.config_error.clear();
        Ok(())
    }

    fn require_connected(&mut self) -> Result<(), String> {
        self.require_valid_config()?;
        if !self.connected {
            return Err("connect to the ECU first".to_string());
        }
        Ok(())
    }

    fn value_index(&self, id: u32) -> Option<usize> {
        self.config.values.iter().position(|def| def.id == id)
    }

    fn def_of(&self, id: u32) -> Option<CalibrationValueDef> {
        self.config.values.iter().find(|def| def.id == id).cloned()
    }

    fn push_job(&mut self, job: Job) -> Result<(), String> {
        if self.jobs.len() >= MAX_QUEUED_JOBS {
            return Err("calibration command queue is full".to_string());
        }
        self.jobs.push_back(job);
        Ok(())
    }

    fn read_steps(&self, def: &CalibrationValueDef, value_id: u32) -> (VecDeque<Step>, bool) {
        let size = def.size();
        if size <= SHORT_UP_LIMIT {
            let mut params = [0u8; 6];
            params[0] = size as u8;
            params[1] = 0;
            params[2..6].copy_from_slice(&def.address.to_be_bytes());
            let steps = VecDeque::from([Step {
                code: CMD_SHORT_UP,
                params,
                reply: ReplyKind::Upload {
                    value_id,
                    offset: 0,
                    len: size,
                },
            }]);
            return (steps, true);
        }
        (self.upload_read_steps(def, value_id), false)
    }

    fn upload_read_steps(&self, def: &CalibrationValueDef, value_id: u32) -> VecDeque<Step> {
        let size = def.size();
        let mut steps = VecDeque::new();
        steps.push_back(set_mta_step(def.address));
        let mut offset = 0usize;
        while offset < size {
            let len = (size - offset).min(MAX_UPLOAD_CHUNK);
            let mut params = [0u8; 6];
            params[0] = len as u8;
            steps.push_back(Step {
                code: CMD_UPLOAD,
                params,
                reply: ReplyKind::Upload {
                    value_id,
                    offset,
                    len,
                },
            });
            offset += len;
        }
        steps
    }

    fn write_steps(
        &self,
        def: &CalibrationValueDef,
        _value_id: u32,
        data: &[u8],
    ) -> Result<(VecDeque<Step>, bool), String> {
        let mut steps = VecDeque::new();
        let mut offset = 0usize;
        while offset < data.len() {
            let len = (data.len() - offset).min(MAX_UPLOAD_CHUNK);
            let address = def
                .address
                .checked_add(offset as u32)
                .ok_or_else(|| format!("{}: address overflow", def.name))?;
            steps.push_back(set_mta_step(address));
            let mut params = [0u8; 6];
            params[0] = len as u8;
            params[1..1 + len].copy_from_slice(&data[offset..offset + len]);
            steps.push_back(Step {
                code: CMD_DNLOAD,
                params,
                reply: ReplyKind::Ack,
            });
            offset += len;
        }
        Ok((steps, def.size() <= SHORT_UP_LIMIT))
    }

    /// Poll the protocol state machine at bus time `sim_us`: flush queued
    /// frames, handle timeouts/retries and start the next queued job.
    pub fn poll(&mut self, sim_us: u64) -> Vec<CanFrame> {
        let mut out = Vec::new();
        let ready = std::mem::take(&mut self.ready);
        for frame in ready {
            out.push(self.make_can_frame(frame, sim_us));
        }

        let mut timed_out = false;
        if let Some(active) = self.active.as_mut()
            && sim_us >= active.sent_at_us.saturating_add(active.timeout_us)
        {
            if active.retries_left > 0 {
                active.retries_left -= 1;
                active.sent_at_us = sim_us;
                let frame = active.frame;
                out.push(self.make_can_frame(frame, sim_us));
            } else {
                timed_out = true;
            }
        }
        if timed_out && let Some(active) = self.active.take() {
            let Active { job, step, .. } = active;
            let msg = format!(
                "timeout waiting for DTO 0x{:X} after {} attempt(s) ({})",
                self.config.dto_id,
                u32::from(self.config.retries) + 1,
                command_name(step.code)
            );
            self.fail_job(job, step, msg);
        }

        loop {
            if self.active.is_some() {
                break;
            }
            let Some(mut job) = self.jobs.pop_front() else {
                break;
            };
            let Some(step) = job.steps.pop_front() else {
                self.finish_job(job);
                continue;
            };
            let ctr = self.ctr;
            self.ctr = self.ctr.wrapping_add(1);
            let mut frame = [0u8; 8];
            frame[0] = step.code;
            frame[1] = ctr;
            frame[2..].copy_from_slice(&step.params);
            let timeout_us = u64::from(self.config.timeout_ms.max(1)) * 1000;
            let retries_left = self.config.retries;
            self.active = Some(Active {
                job,
                step,
                frame,
                ctr,
                sent_at_us: sim_us,
                retries_left,
                timeout_us,
            });
            out.push(self.make_can_frame(frame, sim_us));
            break;
        }
        out
    }

    fn make_can_frame(&self, data: [u8; 8], t_us: u64) -> CanFrame {
        let mut payload = [0u8; MAX_CAN_FD_LEN];
        payload[..8].copy_from_slice(&data);
        CanFrame {
            t_us,
            channel: self.config.bus,
            id: self.config.cro_id,
            extended: self.config.cro_id > 0x7FF,
            len: 8,
            data: payload,
            dir: Direction::Tx,
            flags: FrameFlags::NONE,
        }
    }

    /// Feed every received CAN frame; only frames on the configured DTO id
    /// with a CRM/negative reply for the active request are consumed.
    pub fn on_can_frame(&mut self, frame: &CanFrame, sim_us: u64) {
        if frame.channel != self.config.bus
            || frame.id != self.config.dto_id
            || frame.extended != (self.config.dto_id > 0x7FF)
            || frame.is_error()
        {
            return;
        }
        let Some(active) = self.active.as_ref() else {
            return;
        };
        let expected_ctr = active.ctr;
        let len = usize::from(frame.len).min(MAX_CAN_FD_LEN);
        let outcome = interpret_reply(&frame.data[..len], expected_ctr);
        match outcome {
            Reply::NotForUs => {}
            Reply::Negative { code } => {
                let active = self.active.take().expect("active checked above");
                let Active {
                    job,
                    step,
                    frame: wire,
                    sent_at_us: _,
                    retries_left,
                    timeout_us,
                    ctr,
                } = active;
                if (code == 0x10 || code == 0x11) && retries_left > 0 {
                    self.active = Some(Active {
                        job,
                        step,
                        frame: wire,
                        ctr,
                        sent_at_us: sim_us,
                        retries_left: retries_left - 1,
                        timeout_us,
                    });
                    self.ready.push(wire);
                    return;
                }
                let fallback = if step.code == CMD_SHORT_UP {
                    self.short_up_fallback(job.clone())
                } else {
                    None
                };
                if let Some(job) = fallback {
                    self.jobs.push_front(job);
                    return;
                }
                let msg = format!(
                    "ECU rejected {}: {} (0x{code:02X})",
                    command_name(step.code),
                    error_name(code)
                );
                self.fail_job(job, step, msg);
            }
            Reply::Positive { data } => {
                let active = self.active.take().expect("active checked above");
                let Active { mut job, step, .. } = active;
                match step.reply {
                    ReplyKind::Ack => {}
                    ReplyKind::Version => {
                        if data.len() >= 2 {
                            job.version = Some((data[0], data[1]));
                        }
                    }
                    ReplyKind::ExchangeId => {
                        job.ecu_id = parse_ecu_id(&data);
                    }
                    ReplyKind::Upload {
                        value_id,
                        offset,
                        len,
                    } => {
                        if data.len() < len {
                            let msg = format!(
                                "short UPLOAD response: expected {len} byte(s), got {}",
                                data.len()
                            );
                            self.fail_job(job, step, msg);
                            return;
                        }
                        let _ = value_id;
                        if job.read.len() < offset + len {
                            job.read.resize(offset + len, 0);
                        }
                        job.read[offset..offset + len].copy_from_slice(&data[..len]);
                    }
                }
                if let Some(next) = job.steps.pop_front() {
                    let frame = self.begin_step(job, next, sim_us);
                    self.ready.push(frame);
                } else {
                    self.finish_job(job);
                }
            }
        }
    }

    fn begin_step(&mut self, job: Job, step: Step, sim_us: u64) -> [u8; 8] {
        let ctr = self.ctr;
        self.ctr = self.ctr.wrapping_add(1);
        let mut frame = [0u8; 8];
        frame[0] = step.code;
        frame[1] = ctr;
        frame[2..].copy_from_slice(&step.params);
        let timeout_us = u64::from(self.config.timeout_ms.max(1)) * 1000;
        let retries_left = self.config.retries;
        self.active = Some(Active {
            job,
            step,
            frame,
            ctr,
            sent_at_us: sim_us,
            retries_left,
            timeout_us,
        });
        frame
    }

    fn short_up_fallback(&self, mut job: Job) -> Option<Job> {
        if !job.allow_short_up {
            return None;
        }
        let value_id = job.kind.value_id()?;
        let def = self.def_of(value_id)?;
        job.steps = self.upload_read_steps(&def, value_id);
        job.read = vec![0u8; def.size()];
        job.allow_short_up = false;
        Some(job)
    }

    fn finish_job(&mut self, job: Job) {
        match job.kind {
            JobKind::Connect => {
                self.connected = true;
                self.connecting = false;
                self.error.clear();
                self.status = self.connection_status();
                self.report_operation(self.status.clone());
            }
            JobKind::GetVersion => {
                if let Some(version) = job.version {
                    self.version = Some(version);
                }
                self.status = self.connection_status();
                self.report_operation(self.status.clone());
            }
            JobKind::ExchangeId => {
                if !job.ecu_id.is_empty() {
                    self.ecu_id = job.ecu_id;
                }
                self.status = self.connection_status();
                self.report_operation(self.status.clone());
            }
            JobKind::Disconnect => {
                self.connected = false;
                self.connecting = false;
                self.version = None;
                self.ecu_id.clear();
                self.status = "Disconnected".to_string();
                self.report_operation("Disconnected");
            }
            JobKind::Read { value_id } => {
                let Some(index) = self.value_index(value_id) else {
                    return;
                };
                let def = self.config.values[index].clone();
                if job.read.len() != def.size() {
                    self.states[index].error = format!(
                        "{}: read {} byte(s), expected {}",
                        def.name,
                        job.read.len(),
                        def.size()
                    );
                    self.report_operation(String::new());
                    return;
                }
                {
                    let state = &mut self.states[index];
                    state.current = Some(job.read.clone());
                    if state.baseline.is_none() {
                        state.baseline = Some(job.read.clone());
                    }
                    state.error.clear();
                }
                self.report_operation(format!(
                    "Read {} = {}",
                    def.name,
                    value_display(&def, &job.read)
                ));
            }
            JobKind::Write { value_id, expected } => {
                let Some(index) = self.value_index(value_id) else {
                    return;
                };
                let def = self.config.values[index].clone();
                let error = if job.read.len() != expected.len() {
                    Some(format!(
                        "{}: readback returned {} byte(s), expected {}",
                        def.name,
                        job.read.len(),
                        expected.len()
                    ))
                } else if job.read != expected {
                    Some(format!(
                        "{}: readback mismatch: expected {}, got {}",
                        def.name,
                        hex_bytes(&expected),
                        hex_bytes(&job.read)
                    ))
                } else {
                    None
                };
                if let Some(error) = error {
                    self.states[index].error = error;
                    if job.read.len() == expected.len() {
                        self.states[index].current = Some(job.read);
                    }
                    self.report_operation(String::new());
                    return;
                }
                {
                    let state = &mut self.states[index];
                    state.current = Some(job.read.clone());
                    state.error.clear();
                }
                self.report_operation(format!(
                    "Wrote {} = {} · readback verified",
                    def.name,
                    value_display(&def, &job.read)
                ));
            }
        }
    }

    fn fail_job(&mut self, job: Job, step: Step, msg: String) {
        match job.kind {
            JobKind::ExchangeId => {
                // Identification is informational; keep the session usable.
            }
            JobKind::GetVersion => {
                self.error = format!("GET_CCP_VERSION failed: {msg}");
                self.report_operation(String::new());
            }
            JobKind::Connect => {
                self.connected = false;
                self.connecting = false;
                self.version = None;
                self.ecu_id.clear();
                self.status = "Disconnected".to_string();
                self.error = format!("Connect failed: {msg}");
                self.jobs.clear();
                self.ready.clear();
                self.report_operation(String::new());
            }
            JobKind::Disconnect => {}
            JobKind::Read { value_id } | JobKind::Write { value_id, .. } => {
                if let Some(index) = self.value_index(value_id) {
                    self.states[index].error = format!("{}: {msg}", command_name(step.code));
                }
                self.report_operation(String::new());
            }
        }
    }

    fn connection_status(&self) -> String {
        let mut status = match self.version {
            Some((major, minor)) => format!("Connected · CCP {major}.{minor}"),
            None => "Connected".to_string(),
        };
        if !self.ecu_id.is_empty() {
            status.push_str(" · ");
            status.push_str(&self.ecu_id);
        }
        status
    }

    fn value_busy(&self, value_id: u32) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.job.kind.value_id() == Some(value_id))
            || self
                .jobs
                .iter()
                .any(|job| job.kind.value_id() == Some(value_id))
    }

    pub fn view(&self) -> CalibrationView {
        let values = self
            .config
            .values
            .iter()
            .enumerate()
            .map(|(index, def)| {
                let state = self.states.get(index).cloned().unwrap_or_default();
                let raw = state.current.clone();
                let raw_text = raw.as_deref().and_then(|bytes| def.format_raw(bytes).ok());
                let physical = raw
                    .as_deref()
                    .and_then(|bytes| def.decode_physical(bytes).ok());
                let baseline = state.baseline.clone();
                let baseline_text = baseline
                    .as_deref()
                    .and_then(|bytes| def.format_raw(bytes).ok());
                let baseline_physical = baseline
                    .as_deref()
                    .and_then(|bytes| def.decode_physical(bytes).ok());
                let modified = match (&raw, &baseline) {
                    (Some(current), Some(base)) => current != base,
                    (Some(_), None) => true,
                    (None, _) => false,
                };
                CalibrationValueView {
                    def: def.clone(),
                    raw,
                    raw_text,
                    physical,
                    baseline,
                    baseline_text,
                    baseline_physical,
                    modified,
                    busy: self.value_busy(def.id),
                    error: state.error,
                }
            })
            .collect();
        CalibrationView {
            config: self.config.clone(),
            connected: self.connected,
            connecting: self.connecting,
            status: self.status.clone(),
            error: if self.config_error.is_empty() {
                self.error.clone()
            } else {
                self.config_error.clone()
            },
            config_error: self.config_error.clone(),
            operation_result: self.operation_result.clone(),
            operation_rev: self.operation_rev,
            version: self.version,
            ecu_id: self.ecu_id.clone(),
            values,
            pending: self.jobs.len() + usize::from(self.active.is_some()),
        }
    }
}

fn set_mta_step(address: u32) -> Step {
    let mut params = [0u8; 6];
    params[0] = 0; // address extension
    params[1] = 0;
    params[2..6].copy_from_slice(&address.to_be_bytes());
    Step {
        code: CMD_SET_MTA,
        params,
        reply: ReplyKind::Ack,
    }
}

fn command_name(code: u8) -> &'static str {
    match code {
        CMD_CONNECT => "CONNECT",
        CMD_SET_MTA => "SET_MTA",
        CMD_DNLOAD => "DNLOAD",
        CMD_UPLOAD => "UPLOAD",
        CMD_DISCONNECT => "DISCONNECT",
        CMD_SHORT_UP => "SHORT_UP",
        CMD_EXCHANGE_ID => "EXCHANGE_ID",
        CMD_GET_CCP_VERSION => "GET_CCP_VERSION",
        _ => "command",
    }
}

fn error_name(code: u8) -> &'static str {
    match code {
        0x00 => "acknowledge / no error",
        0x01 => "general reject",
        0x10 => "ECU internal fault",
        0x11 => "ECU busy",
        0x12 => "access denied (seed & key required or wrong key)",
        0x13 => "access locked",
        0x30 => "resource temporarily not accessible",
        _ => "unknown error",
    }
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Human-readable physical + raw value used in completion feedback.
fn value_display(def: &CalibrationValueDef, bytes: &[u8]) -> String {
    let raw = def.format_raw(bytes).unwrap_or_else(|_| hex_bytes(bytes));
    match def.decode_physical(bytes) {
        Ok(physical) => {
            let unit = def.unit.trim();
            if unit.is_empty() {
                format!("{} (raw {})", format_number(physical), raw)
            } else {
                format!("{} {} (raw {})", format_number(physical), unit, raw)
            }
        }
        Err(_) => format!("raw {raw}"),
    }
}

fn parse_ecu_id(data: &[u8]) -> String {
    let trimmed: Vec<u8> = data.iter().copied().take_while(|byte| *byte != 0).collect();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed
        .iter()
        .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
    {
        String::from_utf8_lossy(&trimmed).trim().to_string()
    } else {
        format!("0x{}", hex_bytes(&trimmed).replace(' ', ""))
    }
}

enum Reply {
    Positive { data: Vec<u8> },
    Negative { code: u8 },
    NotForUs,
}

/// Interpret a DTO frame. CCP ECUs differ in whether the CRM puts the counter
/// in byte 1 (with return code in byte 2) or the return code in byte 1 (with
/// the counter in byte 2); both layouts keep payload bytes in 3..7. The
/// echoed counter disambiguates, with a lenient zero-counter fallback.
fn interpret_reply(frame: &[u8], expected_ctr: u8) -> Reply {
    if frame.len() < 3 {
        return Reply::NotForUs;
    }
    match frame[0] {
        PID_CRM => {
            let byte1 = frame[1];
            let byte2 = frame[2];
            if byte1 == expected_ctr && byte2 == 0 {
                return Reply::Positive {
                    data: frame[3..].to_vec(),
                };
            }
            if byte2 == expected_ctr && byte1 == 0 {
                return Reply::Positive {
                    data: frame[3..].to_vec(),
                };
            }
            if byte1 == expected_ctr && byte2 != 0 {
                return Reply::Negative { code: byte2 };
            }
            if byte2 == expected_ctr && byte1 != 0 {
                return Reply::Negative { code: byte1 };
            }
            if byte1 == 0 && byte2 != 0 {
                return Reply::Negative { code: byte2 };
            }
            if byte2 == 0 && byte1 != 0 {
                return Reply::Negative { code: byte1 };
            }
            Reply::NotForUs
        }
        PID_EVENT => {
            let byte1 = frame[1];
            let byte2 = frame[2];
            if byte1 == expected_ctr {
                return Reply::Negative { code: byte2 };
            }
            if byte2 == expected_ctr {
                return Reply::Negative { code: byte1 };
            }
            if byte1 == 0 && byte2 != 0 {
                return Reply::Negative { code: byte2 };
            }
            Reply::NotForUs
        }
        _ => Reply::NotForUs,
    }
}

/// Build a CRO frame helper (also used by tests and tools).
#[cfg(test)]
pub fn build_cro(code: u8, ctr: u8, params: [u8; 6]) -> [u8; 8] {
    let mut frame = [0u8; 8];
    frame[0] = code;
    frame[1] = ctr;
    frame[2..].copy_from_slice(&params);
    frame
}

/// Encode a SHORT_UP request parameter block: size (1..4), addr_ext, address BE.
#[cfg(test)]
pub fn short_up_params(size: u8, addr_ext: u8, address: u32) -> Result<[u8; 6], String> {
    if !(1..=4).contains(&size) {
        return Err("SHORT_UP size must be 1..4".to_string());
    }
    let mut params = [0u8; 6];
    params[0] = size;
    params[1] = addr_ext;
    params[2..6].copy_from_slice(&address.to_be_bytes());
    Ok(params)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(
        id: u32,
        name: &str,
        address: u32,
        ty: CalibrationValueType,
        endian: ByteOrder,
    ) -> CalibrationValueDef {
        CalibrationValueDef {
            id,
            name: name.to_string(),
            address,
            value_type: ty,
            endian,
            factor: 1.0,
            offset: 0.0,
            unit: String::new(),
            min: None,
            max: None,
            read_only: false,
        }
    }

    fn test_config(values: Vec<CalibrationValueDef>) -> CalibrationConfig {
        CalibrationConfig {
            bus: 0,
            cro_id: 0x600,
            dto_id: 0x700,
            station_address: 1,
            timeout_ms: 100,
            retries: 2,
            values,
        }
    }

    #[derive(Default)]
    struct FakeEcu {
        memory: BTreeMap<u32, u8>,
        mta: u32,
        connected: bool,
        reject_short_up: bool,
        ignore_next: usize,
        layout_counter_first: bool,
        last_commands: Vec<u8>,
    }

    impl FakeEcu {
        fn set_bytes(&mut self, address: u32, bytes: &[u8]) {
            for (index, byte) in bytes.iter().enumerate() {
                self.memory.insert(address + index as u32, *byte);
            }
        }

        fn bytes(&self, address: u32, len: usize) -> Vec<u8> {
            (0..len)
                .map(|offset| *self.memory.get(&(address + offset as u32)).unwrap_or(&0))
                .collect()
        }

        fn reply(&mut self, ctr: u8, return_code: u8, data: &[u8]) -> [u8; 8] {
            let mut out = [0u8; 8];
            out[0] = PID_CRM;
            if self.layout_counter_first {
                out[1] = ctr;
                out[2] = return_code;
            } else {
                out[1] = return_code;
                out[2] = ctr;
            }
            for (index, byte) in data.iter().take(5).enumerate() {
                out[3 + index] = *byte;
            }
            out
        }

        fn nack(&mut self, ctr: u8, code: u8) -> [u8; 8] {
            let mut out = [0u8; 8];
            out[0] = PID_EVENT;
            if self.layout_counter_first {
                out[1] = ctr;
                out[2] = code;
            } else {
                out[1] = code;
                out[2] = ctr;
            }
            out
        }

        fn handle(&mut self, frame: &[u8]) -> Option<[u8; 8]> {
            self.last_commands.push(frame[0]);
            if self.ignore_next > 0 {
                self.ignore_next -= 1;
                return None;
            }
            let cmd = frame[0];
            let ctr = frame[1];
            match cmd {
                CMD_CONNECT => {
                    let station = u16::from_le_bytes([frame[2], frame[3]]);
                    if station == 1 {
                        self.connected = true;
                        Some(self.reply(ctr, 0, &[]))
                    } else {
                        Some(self.nack(ctr, 0x01))
                    }
                }
                CMD_GET_CCP_VERSION => Some(self.reply(ctr, 0, &[2, 1])),
                CMD_EXCHANGE_ID => Some(self.reply(ctr, 0, b"ECU1")),
                CMD_DISCONNECT => {
                    self.connected = false;
                    Some(self.reply(ctr, 0, &[]))
                }
                CMD_SET_MTA => {
                    self.mta = u32::from_be_bytes([frame[4], frame[5], frame[6], frame[7]]);
                    Some(self.reply(ctr, 0, &[]))
                }
                CMD_UPLOAD => {
                    if !self.connected {
                        return Some(self.nack(ctr, 0x30));
                    }
                    let len = usize::from(frame[2]);
                    let data = self.bytes(self.mta, len);
                    self.mta += len as u32;
                    Some(self.reply(ctr, 0, &data))
                }
                CMD_DNLOAD => {
                    if !self.connected {
                        return Some(self.nack(ctr, 0x30));
                    }
                    let len = usize::from(frame[2]);
                    self.set_bytes(self.mta, &frame[3..3 + len]);
                    self.mta += len as u32;
                    Some(self.reply(ctr, 0, &[]))
                }
                CMD_SHORT_UP => {
                    if self.reject_short_up {
                        return Some(self.nack(ctr, 0x01));
                    }
                    let len = usize::from(frame[2]);
                    let addr = u32::from_be_bytes([frame[4], frame[5], frame[6], frame[7]]);
                    let data = self.bytes(addr, len);
                    Some(self.reply(ctr, 0, &data))
                }
                _ => Some(self.nack(ctr, 0x01)),
            }
        }
    }

    fn dto_from(frame: [u8; 8]) -> CanFrame {
        let mut payload = [0u8; MAX_CAN_FD_LEN];
        payload[..8].copy_from_slice(&frame);
        CanFrame {
            t_us: 0,
            channel: 0,
            id: 0x700,
            extended: false,
            len: 8,
            data: payload,
            dir: Direction::Rx,
            flags: FrameFlags::NONE,
        }
    }

    fn drive(runtime: &mut CcpRuntime, ecu: &mut FakeEcu, now: &mut u64) {
        for _ in 0..500 {
            let frames = runtime.poll(*now);
            if frames.is_empty() {
                if runtime.active.is_none() && runtime.jobs.is_empty() && runtime.ready.is_empty() {
                    return;
                }
                if let Some(deadline) = runtime.next_deadline(*now) {
                    *now = (*now).max(deadline);
                    continue;
                }
                return;
            }
            for frame in frames {
                let data = &frame.data[..8];
                if let Some(reply) = ecu.handle(data) {
                    let dto = dto_from(reply);
                    runtime.on_can_frame(&dto, *now);
                }
            }
            *now += 1_000;
        }
        panic!("protocol did not settle");
    }

    #[test]
    fn value_encoding_respects_type_and_endianness() {
        let u16_be = def(1, "v", 0, CalibrationValueType::U16, ByteOrder::Big);
        assert_eq!(
            u16_be.encode_physical(0x1234 as f64).unwrap(),
            vec![0x12, 0x34]
        );
        assert_eq!(
            u16_be.decode_physical(&[0x12, 0x34]).unwrap(),
            0x1234 as f64
        );
        let i16_le = def(2, "i", 0, CalibrationValueType::I16, ByteOrder::Little);
        assert_eq!(i16_le.encode_raw(-2.0).unwrap(), vec![0xFE, 0xFF]);
        assert_eq!(i16_le.decode_physical(&[0xFE, 0xFF]).unwrap(), -2.0);
        let f32_be = def(3, "f", 0, CalibrationValueType::F32, ByteOrder::Big);
        let bytes = f32_be.encode_physical(1.5).unwrap();
        assert_eq!(bytes, 1.5f32.to_be_bytes().to_vec());
        assert_eq!(f32_be.decode_physical(&bytes).unwrap(), 1.5);
        let scaled = CalibrationValueDef {
            factor: 0.25,
            offset: -40.0,
            min: Some(-40.0),
            max: Some(1000.0),
            unit: "rpm".to_string(),
            ..def(4, "rpm", 0, CalibrationValueType::U16, ByteOrder::Little)
        };
        let bytes = scaled.encode_physical(360.0).unwrap();
        assert_eq!(scaled.decode_physical(&bytes).unwrap(), 360.0);
        assert!(scaled.encode_physical(1001.0).is_err());
        assert!(u16_be.encode_raw(1.5).is_err());
        assert!(u16_be.encode_raw(70000.0).is_err());
    }

    #[test]
    fn short_up_request_shape_is_exact() {
        let params = short_up_params(4, 0, 0x1234_5678).unwrap();
        assert_eq!(
            build_cro(CMD_SHORT_UP, 7, params),
            [0x0F, 7, 4, 0, 0x12, 0x34, 0x56, 0x78]
        );
        assert_eq!(
            build_cro(CMD_SET_MTA, 1, set_mta_step(0x1234_5678).params),
            [0x02, 1, 0, 0, 0x12, 0x34, 0x56, 0x78]
        );
    }

    #[test]
    fn connect_read_write_verify_and_restore_round_trip() {
        for layout_counter_first in [false, true] {
            let mut rpm = CalibrationValueDef {
                factor: 0.25,
                offset: -40.0,
                min: Some(-40.0),
                max: Some(1000.0),
                unit: "rpm".to_string(),
                ..def(
                    1,
                    "EngineSpeed",
                    0x2000,
                    CalibrationValueType::U16,
                    ByteOrder::Big,
                )
            };
            rpm.read_only = false;
            let flags = def(
                2,
                "Flags",
                0x2010,
                CalibrationValueType::U8,
                ByteOrder::Little,
            );
            let config = test_config(vec![rpm, flags]);
            let mut ecu = FakeEcu {
                layout_counter_first,
                ..Default::default()
            };
            ecu.set_bytes(0x2000, &(4000u16).to_be_bytes()); // 4000 raw => 960 rpm
            ecu.set_bytes(0x2010, &[0x05]);
            let mut runtime = CcpRuntime::new();
            runtime.set_config(config, BTreeMap::new(), BTreeMap::new());
            runtime.connect(1).unwrap();
            let mut now = 0;
            drive(&mut runtime, &mut ecu, &mut now);
            let view = runtime.view();
            assert!(
                view.connected,
                "connected under layout {layout_counter_first}"
            );
            assert_eq!(view.version, Some((2, 1)));
            assert_eq!(view.ecu_id, "ECU1");
            assert_eq!(
                view.operation_result, "Connected · CCP 2.1 · ECU1",
                "positive CCP responses confirm the connected session"
            );

            runtime.read_all().unwrap();
            drive(&mut runtime, &mut ecu, &mut now);
            let view = runtime.view();
            assert_eq!(view.values[0].physical, Some(960.0));
            assert_eq!(view.values[0].baseline, view.values[0].raw);
            assert_eq!(view.values[1].physical, Some(5.0));
            assert!(!view.values[0].modified);
            assert!(
                view.operation_result.contains("Read Flags = 5"),
                "{}",
                view.operation_result
            );

            runtime.write_physical(1, 100.0).unwrap();
            drive(&mut runtime, &mut ecu, &mut now);
            let view = runtime.view();
            assert_eq!(
                view.values[0].physical,
                Some(100.0),
                "readback confirms the written physical value"
            );
            assert!(view.values[0].modified);
            assert_eq!(ecu.bytes(0x2000, 2), (560u16).to_be_bytes().to_vec());
            assert!(view.values[0].error.is_empty());
            assert!(
                view.operation_result
                    .contains("Wrote EngineSpeed = 100 rpm (raw 560) · readback verified"),
                "{}",
                view.operation_result
            );

            runtime.write_raw(2, 7.0).unwrap();
            drive(&mut runtime, &mut ecu, &mut now);
            assert_eq!(ecu.bytes(0x2010, 1), vec![7]);

            runtime.restore(&[1]).unwrap();
            drive(&mut runtime, &mut ecu, &mut now);
            let view = runtime.view();
            assert_eq!(view.values[0].physical, Some(960.0));
            assert_eq!(view.values[0].baseline, view.values[0].raw);
            assert!(!view.values[0].modified);
            assert_eq!(ecu.bytes(0x2000, 2), (4000u16).to_be_bytes().to_vec());
        }
    }

    #[test]
    fn short_up_rejection_falls_back_to_set_mta_upload() {
        let config = test_config(vec![def(
            1,
            "Byte",
            0x3000,
            CalibrationValueType::U8,
            ByteOrder::Little,
        )]);
        let mut ecu = FakeEcu {
            reject_short_up: true,
            ..Default::default()
        };
        ecu.set_bytes(0x3000, &[0x2A]);
        let mut runtime = CcpRuntime::new();
        runtime.set_config(config, BTreeMap::new(), BTreeMap::new());
        runtime.connect(1).unwrap();
        let mut now = 0;
        drive(&mut runtime, &mut ecu, &mut now);
        runtime.read_value(1).unwrap();
        drive(&mut runtime, &mut ecu, &mut now);
        let view = runtime.view();
        assert_eq!(view.values[0].physical, Some(42.0));
        assert!(
            ecu.last_commands.contains(&CMD_SET_MTA),
            "fallback uses SET_MTA + UPLOAD"
        );
    }

    #[test]
    fn timeout_retries_then_reports_connection_failure() {
        let config = test_config(vec![]);
        let mut runtime = CcpRuntime::new();
        runtime.set_config(config, BTreeMap::new(), BTreeMap::new());
        runtime.connect(1).unwrap();
        let mut now = 0;
        let mut attempts = 0;
        for _ in 0..20 {
            let frames = runtime.poll(now);
            attempts += frames.len();
            if frames.is_empty() && runtime.active.is_none() {
                break;
            }
            now = runtime.next_deadline(now).unwrap_or(now + 100_000);
        }
        assert_eq!(attempts, 3, "initial attempt plus two retries");
        let view = runtime.view();
        assert!(!view.connecting);
        assert!(!view.connected);
        assert!(view.error.contains("timeout"), "{}", view.error);
        assert!(view.error.contains("CONNECT"), "{}", view.error);
        assert!(
            view.operation_result.is_empty(),
            "failed connect clears the stale in-progress notice"
        );
    }

    #[test]
    fn read_only_and_invalid_config_are_rejected() {
        let mut value = def(1, "Locked", 0, CalibrationValueType::U16, ByteOrder::Big);
        value.read_only = true;
        let mut runtime = CcpRuntime::new();
        runtime.set_config(test_config(vec![value]), BTreeMap::new(), BTreeMap::new());
        runtime.connect(1).unwrap();
        let mut ecu = FakeEcu::default();
        let mut now = 0;
        drive(&mut runtime, &mut ecu, &mut now);
        assert!(runtime.read_all().is_ok());
        drive(&mut runtime, &mut ecu, &mut now);
        let error = runtime.write_physical(1, 1.0).unwrap_err();
        assert!(error.contains("read-only"), "{error}");
        let mut bad = test_config(vec![]);
        bad.cro_id = bad.dto_id;
        runtime.set_config(bad, BTreeMap::new(), BTreeMap::new());
        assert!(runtime.connect(1).unwrap_err().contains("differ"));
    }

    #[test]
    fn late_error_layout_and_event_nack_are_understood() {
        let mut value = def(1, "V", 0, CalibrationValueType::U8, ByteOrder::Little);
        value.read_only = false;
        let config = test_config(vec![value]);
        let mut runtime = CcpRuntime::new();
        runtime.set_config(config, BTreeMap::new(), BTreeMap::new());
        runtime.connect(1).unwrap();
        let frames = runtime.poll(0);
        assert_eq!(frames.len(), 1);
        let mut frame = [0u8; 8];
        frame[0] = PID_CRM;
        frame[1] = 0;
        frame[2] = 0x30;
        let mut dto = dto_from(frame);
        runtime.on_can_frame(&dto, 1);
        assert!(!runtime.view().connected);
        assert!(
            runtime.view().error.contains("resource temporarily"),
            "{}",
            runtime.view().error
        );

        let mut runtime = CcpRuntime::new();
        runtime.set_config(test_config(vec![]), BTreeMap::new(), BTreeMap::new());
        runtime.connect(1).unwrap();
        let _ = runtime.poll(0);
        frame = [0u8; 8];
        frame[0] = PID_EVENT;
        frame[1] = 0;
        frame[2] = 0x12;
        dto = dto_from(frame);
        runtime.on_can_frame(&dto, 1);
        assert!(!runtime.view().connected);
        assert!(
            runtime.view().error.contains("access denied"),
            "{}",
            runtime.view().error
        );
    }
}
