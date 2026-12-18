import type { Band } from "./bands";
export interface ReplayRecording {
  path: string;
  name: string;
  folder: string;
  size: number;
  modifiedMs: number;
}

export interface FsEntry {
  name: string;
  path: string;
  dir: boolean;
  size: number;
  modifiedMs: number;
}

export interface FsRoot {
  name: string;
  path: string;
}

export interface FsList {
  path: string;
  parent: string | null;
  roots: FsRoot[];
  entries: FsEntry[];
  truncated: boolean;
}

export interface State {
  measuring: boolean;
  tracePaused: boolean;
  recording: boolean;
  recordFile: string;
  recordEthFile: string;
  recorders: Recorder[];
  recordFilter: string;
  recordDraft: string;
  recordFormat: number;
  mode: string;
  markers: number[];
  frames: number;
  fps: number;
  traceLen: number;
  historyBudgetBytes: number;
  simTimeUs: number;
  status: string;
  project: string;
  projectPath: string;
  dirty: boolean;
  log: string;
  logInfo: string;
  runMode: string;
  replayPosUs: number | null;
  replayTotalUs: number | null;
  replaySpeed: number;
  replayFast: boolean;
  replayGenerators: boolean;
  replayAnalysis: {
    path: string;
    durationUs?: number | null;
    frames: number;
    can: [number, number][];
    fr: [number, number][];
    eth: [number, number][];
  } | null;
  replayAnalyzing: boolean;
  replayProgress: number | null;
  recentProjects: string[];
  recentLogs: string[];
  replayFolders: string[];
  replayFiles: string[];
  replayRecordings: ReplayRecording[];
  workspace: unknown;
  panelPages: unknown[];
  someip: SomeIpEvent[];
  someipIssues: string[];
  someipServices: SomeIpService[];
  someipSubscriptions: SomeIpSubscription[];
  configRev: number;
  workspaceRev: number;
  reference: {
    name: string;
    signals: {
      key: string;
      name: string;
      bus: string;
      unit: string;
      points: [number, number][];
    }[];
  } | null;
  referenceRev: number;
  derived: DerivedDef[];
  replayMap: ReplayMap;
  buses: Bus[];
  arxmlScan?: ArxmlScan;
  realBus: boolean;
  hwRefresh: number;
  tx: TxEntry[];
  frTx: FrTxEntry[];
  blocks: ReplayBlock[];
  triggers: TriggerEntry[];
  /// Recent trigger edges, oldest first (runtime only).
  triggerFires: TriggerFire[];
  triggerLimits: TriggerLimits;
  sysvars: SysVar[];
  bandSets: BandSet[];
  values: ValuesWindow[];
  states: StateWindow[];
  stateRows: StateRow[];
  stateWindowS: number;
  scripts: ScriptInfo[];
  busStats: BusStats[];
  specRows: SpecRow[];
  specTolerance: number;
  specGrace: number;
  specPeriodic: number;
  stats: StatsRow[];
  channels: Channel[];
  messages: Message[];
  write: WriteLine[];
  series: SeriesPoint[];
}

export interface SignalSeries {
  key: string;
  name: string;
  bus: string;
  unit: string;
  color: number;
  label?: string | null;
  /** Read-only: subscribe and show at cursors without drawing a lane. */
  read: boolean;
  /** `[seconds, value]`, oldest first. */
  points: [number, number][];
}

export interface CatalogSignal {
  key: string;
  name: string;
  unit: string;
  min: number;
  max: number;
  /// Declared start value in physical units (CAN only).
  initial?: number;
  /// `CM_ SG_` description, when the database carries one.
  comment?: string;
  /// I-SIGNAL-GROUP name, when the model declares one.
  group?: string;
}

export interface CatalogMessage {
  id: number;
  extended: boolean;
  name: string;
  frame?: string;
  /// `CM_ BO_` description, when the database carries one.
  comment?: string;
  /// CAN FD, declared by `VFrameFormat` or implied by a DLC above 8 bytes.
  fd?: boolean;
  /// Ethernet payload bytes after the project's L2-header convention.
  length?: number;
  signals: CatalogSignal[];
}

export interface CatalogChannel {
  kind: string;
  index: number;
  name: string;
  /// Cluster names the description carries, for the named FR/ETH spellings.
  aliases?: string[];
  messages: CatalogMessage[];
}

export interface Catalog {
  channels: CatalogChannel[];
}

export interface ReplayMapRow {
  raw: number;
  count: number;
  /// The bus the core actually uses; null means these frames are dropped.
  target: number | null;
  /// Whether the project stores a deliberate choice for this channel.
  configured: boolean;
}

export interface ReplayMap {
  can: ReplayMapRow[];
  fr: ReplayMapRow[];
  eth: ReplayMapRow[];
}

export interface BusDescription {
  kind: "dbc" | "arxml" | "fibex" | "manual" | string;
  path: string;
  cluster?: string;
}

export interface ArxmlScan {
  path: string;
  clusters: { kind: "can" | "flexray" | "ethernet" | string; name: string }[];
}

export interface CanBusDetail {
  bitrateKbps: number;
  fdDataKbps: number;
  nodes: BusNode[];
  attached: HwAttachment | null;
}

export interface FlexRaySlotChoice {
  slot: number;
  name: string;
  node: string;
}

export interface FlexRayBusDetail {
  cluster: string;
  attached: boolean;
  channel: number;
  cycleUs: number;
  txSlots: FlexRaySlotChoice[];
}

export interface EthernetBusDetail {
  clusters: number;
  pdus: number;
  endpoints: number;
  pduNames: string[];
  endpointList: EthEndpoint[];
  attached?: string;
}

export interface EthEndpoint {
  name: string;
  ip: string;
  port: number;
  protocol: string;
  connector: string;
  pdu: string;
}

export interface HwAttachment {
  driver: string;
  adapter: number;
  kbps: number;
  fd: boolean;
  canTx: boolean;
  txFail: { reason: string; count: number } | null;
}

export interface BusNode {
  name: string;
  simulated: boolean;
  entries: number;
  ecu?: number;
}

export interface Bus {
  index: number;
  id: number;
  kind: "can" | "flexray" | "ethernet";
  name: string;
  frames: number;
  source: string;
  descriptions: BusDescription[];
  can?: CanBusDetail;
  flexray?: FlexRayBusDetail;
  ethernet?: EthernetBusDetail;
}

export interface HwChannel {
  driver: string;
  index: number;
  name: string;
  detail: string | null;
}

export interface Hardware {
  channels: HwChannel[];
  frChannels: HwChannel[];
  ethChannels: EthChannel[];
  error: string;
  frError: string;
  ethError: string;
}

export interface EthChannel {
  device: string;
  name: string;
}

export interface ReplayBlock {
  id: number;
  name: string;
  channel: number;
  path: string;
  nodeFilter: string | null;
  ids: [number, boolean][];
  enabled: boolean;
  frames: number;
  error: string | null;
}

export interface FrTxEntry {
  bus: number;
  busName: string;
  slot: number;
  name: string;
  node: string;
  active: boolean;
  cycleUs: number;
  dataText: string;
  sentText: string;
  muted: boolean;
  undescribed: boolean;
}

export interface TriggerEntry {
  summary: string;
  action: string;
  kind: string;
  enabled: boolean;
  fired: number;
  level: boolean;
  lastFireUs: number;
  ch: number;
  id: number;
  ext: boolean;
  signal: string;
  threshold: number;
  rising: boolean;
  bus: number;
  slot: number;
  varKey: string;
  derivedId: string;
  actionKind: string;
  recorder: number;
  sendCh: number;
  sendId: number;
  cooldownMs: number;
  maxFires: number;
  sysVarKey: string;
  sysVarValue: number;
  scriptName: string;
  scriptValue: number | null;
  sendFrame: string;
  sendData: string;
  someipMethod?: number;
  someipClient?: number;
  someipSession?: number;
  someipType?: number;
  someipTransport?: "udp" | "tcp";
  someipHost?: string;
  someipPort?: number;
  condSomeipMethod?: number;
  condSomeipType?: number;
  someipValues?: Record<string, number>;
  offset: number;
  mask: number;
  value: number;
  vlan: number | null;
  preFrames: number | null;
  postFrames: number | null;
}

export interface TriggerFire {
  index: number;
  atUs: number;
  text: string;
  action: string;
  result: string;
  ok: boolean;
}

export interface ScriptFunctionHelp {
  name: string;
  usage: string;
}

export interface BandSet {
  id: string;
  name: string;
  bands: Band[];
}

export interface SysVar {
  namespace: string;
  name: string;
  /// Synthetic stream key; absent in older fixtures.
  key?: string;
  value: number;
  init: number;
  min: number | null;
  max: number | null;
  unit: string;
  comment: string;
  labelSets: BandSet[];
  bandSetId?: string | null;
}

export interface MeasurementFilter {
  id: string;
  name: string;
  text: string;
  enabled: boolean;
}

export interface Recorder {
  id: number;
  name: string;
  enabled: boolean;
  recording: boolean;
  recordPath: string;
  lastRecord: string;
  lastEthRecord: string;
  filterText: string;
}

export interface ValueRow {
  kind: string;
  ch: number;
  id: number;
  ext: boolean;
  frame?: string;
  name: string;
  /// Canonical `sig:` key; row drag sends it back with a target slot.
  key: string;
  label: string;
  bus: string;
  /// `Frame / PDU / Signal` from the loaded model; absent for derived rows.
  path?: string;
  value: number;
  hasValue: boolean;
  /// Enum label or formatted number shown in the Values row.
  valueText: string;
  unit: string;
  digits: number;
  raw: string;
  min: string;
  avg: string;
  max: string;
  frac: number;
  /// Ordered display bands; last band is open-ended.
  bands: Band[];
  bandSetId?: string | null;
  bar: "none" | "range" | "bands";
}

export interface ValuesWindow {
  id: number;
  name: string;
  /// One or two Values row columns.
  columns: number;
  rows: ValueRow[];
}

export interface StateWindow {
  id: number;
  name: string;
  timeWindowS: number;
  rows: StateRow[];
}

export interface StateBand {
  start: number;
  end: number;
  label: string;
  color: number;
}

export interface StateRule {
  bands: Band[];
  bandSetId?: string | null;
}

export interface DerivedSource {
  name: string;
  key: string;
}

export interface DerivedDef {
  id: string;
  name: string;
  unit: string;
  expression: string;
  bands: Band[];
  bandSetId?: string | null;
  sources?: DerivedSource[];
  error?: string;
}

export interface StateRow {
  kind: string;
  ch: number;
  id: number;
  ext: boolean;
  frame?: string;
  name: string;
  /// Canonical `sig:` key, matching the catalog's selected signal keys.
  key: string;
  bus: string;
  current: string;
  bands: StateBand[];
  rule: StateRule | null;
}

export interface ScriptInfo {
  id: number;
  name: string;
  channel: number;
  attachedBus: number | null;
  attachedNode: string | null;
  enabled: boolean;
  running: boolean;
  errored: boolean;
  filePath: string;
  logLen: number;
  lastLog: string;
  panelActions: string[];
}

export interface ScriptIssue {
  line: number;
  col: number | null;
  message: string;
}

export interface ScriptTest {
  name: string;
  runs: number;
  failures: number;
  line: number;
  timeS: number;
}

export interface ScriptCheckSummary {
  handlers: number;
  sends: string[];
  receives: string[];
  lines: string[];
}

export interface Script extends ScriptInfo {
  /// Content currently applied to the runtime node.
  source: string;
  /// Content last saved to / loaded from the linked .rxcan file.
  fileSource: string;
  checkedSource: string | null;
  checkIssue: ScriptIssue | null;
  checkSummary: ScriptCheckSummary | null;
  tests: ScriptTest[];
  log: string[];
  issue: ScriptIssue | null;
}

export interface BusStatRow {
  label: string;
  current: string;
  min: string;
  max: string;
  avg: string;
}

export interface BusStats {
  name: string;
  kbps: number;
  loadNow: number;
  loadHistory: number[];
  rows: BusStatRow[];
}

export interface SpecRow {
  name: string;
  addr: string;
  bus: string;
  rule: string;
  declared: string;
  measured: string;
  count: number;
  first: string;
  last: string;
}

export interface StatsRow {  label: string;
  bus: string;
  count: number;
  minMs: string;
  avgMs: string;
  maxMs: string;
  jitterMs: string;
  share: string;
  len: number;
}

export interface TriggerLimits {
  preFrames: number;
  postFrames: number;
  markerCap: number;
}

export interface TriggerEdit {
  index: number;
  kind: string;
  ch: number;
  id: number;
  ext: boolean;
  signal: string;
  threshold: number;
  rising: boolean;
  bus: number;
  slot: number;
  key: string;
  derivedId: string;
  action: string;
  recorder: number;
  sendCh: number;
  sendId: number;
  cooldownMs: number;
  maxFires: number;
  sysVarKey: string;
  sysVarValue: number | null;
  scriptName: string;
  scriptValue: number | null;
  sendFrame: string;
  sendData: string;
  someipMethod?: number;
  someipClient?: number;
  someipSession?: number;
  someipType?: number;
  someipTransport?: "udp" | "tcp";
  someipHost?: string;
  someipPort?: number;
  condSomeipMethod?: number;
  condSomeipType?: number;
  someipValues?: Record<string, number>;
  offset: number;
  mask: number;
  value: number;
  vlan: number | null;
  preFrames: number | null;
  postFrames: number | null;
}

export interface SomeIpEvent {
  tUs: number;
  bus: number;
  tx: boolean;
  transport: string;
  src: string;
  dst: string;
  srcPort: number;
  dstPort: number;
  service: number;
  method: number;
  messageType: number;
  returnCode: number;
  client: number;
  session: number;
  interfaceVersion: number;
  protocolVersion: number;
  length: number;
  payload: number[];
  decoded: { name: string; text: string; numeric?: number | null }[];
  decodeError?: string;
  sd: SdEntry[] | null;
}

export interface SomeIpService {
  id: number;
  name: string;
  bus: number;
  busName: string;
  major: number;
  source: string;
  methods: SomeIpMember[];
  events: SomeIpMember[];
  instances: SomeIpInstance[];
}

export interface SomeIpMember {
  id: number;
  name: string;
  fields: string[];
  /// Editable leaves with the type facts the Panel picker needs. Older
  /// backends omit it; the picker then falls back to the text field.
  fieldDefs?: SomeIpFieldDef[];
  inputFieldDefs?: SomeIpFieldDef[];
  outputFieldDefs?: SomeIpFieldDef[];
}

export interface SomeIpFieldDef {
  name: string;
  kind: "number" | "text";
  unit: string;
  min?: number | null;
  max?: number | null;
  /// TEXTTABLE labels for enum fields.
  labels?: [number, string][];
}

export interface SomeIpSubscription {
  bus: number;
  service: number;
  instance: number;
  eventgroup: number;
  ip: string;
  port: number;
  ttl: number;
}

export interface SomeIpInstance {
  id: number;
  major: number;
  minor: number;
  eventgroups: number[];
  endpoint: string;
}

export interface SdEntry {
  kind: number;
  service: number;
  instance: number;
  major: number;
  ttl: number;
  minor: number;
  eventgroup: number | null;
  endpoints: SdEndpoint[];
  configuration: string[];
}

export interface SdEndpoint {
  address: string;
  port: number;
  protocol: number;
}

export interface TxSource {
  name: string;
  kind: string;
  lo: number;
  hi: number;
  periodUs: number;
  phaseUs: number;
  seq: number[];
  seed: number;
  redrawUs: number;
}

export interface TxEntry {
  channel: number;
  bus: string;
  id: number;
  name: string;
  node: string;
  active: boolean;
  gateOpen: boolean;
  fd: boolean;
  brs: boolean;
  cycleUs: number;
  dataText: string;
  sentText: string;
  muted: boolean;
  srcs: TxSource[];
}

/** Per-poll tail plus the optional state patch. Fields are absent when the
 * client already has the matching revision; absent trace/signal arrays mean
 * no change since the cursor sent in the request. */
export interface Snapshot extends Partial<State> {
  stateRev: number;
  traceEpoch: number;
  traceSeq: number;
  traceSeed?: Frame[];
  traceDelta?: Frame[];
  signalsEpoch: number;
  signalsMaxT: number;
  signalsSeed?: SignalSeries[];
  signalsDelta?: SignalSeries[];
}

export interface SeriesPoint {
  total: number;
  busRates: number[];
  busLoads: number[];
}

export interface Channel {
  name: string;
  bitrateKbps: number;
  fdDataKbps: number;
}

export interface Frame {
  kind: string;
  addr: string;
  tUs: number;
  bus: number;
  busName: string;
  id: number;
  extended: boolean;
  name: string;
  dir: "Rx" | "Tx";
  len: number;
  data: string;
  fd: boolean;
  brs: boolean;
}

export interface MessageSignal {
  name: string;
  value: string;
  raw: number;
  unit: string;
  label?: string | null;
}

export interface MessageE2e {
  profile: number;
  dataId?: number | null;
  counter?: number | null;
  crc?: number | null;
  crcOk?: boolean | null;
  crcChecked: number;
  crcFail: number;
  frames: number;
  repeats: number;
  gaps: number;
  jumps: number;
}

export interface Message {
  key: string;
  kind: string;
  addr: string;
  bus: number;
  busName: string;
  id: number;
  extended: boolean;
  name: string;
  count: number;
  cycleMs: number;
  len: number;
  data: string;
  signalCount: number;
  signals?: MessageSignal[];
  e2e?: MessageE2e;
}

export interface WriteLine {
  wallUs: number;
  kind: "script" | "info" | "warn" | "error";
  text: string;
}

export type Command =
  | { type: "start" }
  | { type: "stop" }
  | { type: "pause"; on: boolean }
    | { type: "replay_play_to"; target_us: number }
  | { type: "replay_play_for"; duration_us: number }
  | { type: "set_replay_speed"; speed: number; fast?: boolean }
  | { type: "set_history_budget"; bytes: number }
  | { type: "set_replay_generators"; on: boolean }
  | { type: "analyze_replay"; path: string }
  | {
      type: "set_replay_channel";
      kind: string;
      raw: number;
      /// "same" clears the entry, "drop" is an explicit no-replay.
      target: "same" | "drop" | number;
    }
  | { type: "record_toggle"; name: string | null; format: number | null }
  | { type: "set_record_settings"; name: string; format: number }
  | { type: "set_record_filter"; text: string }
  | { type: "add_recorder"; name: string }
  | { type: "remove_recorder"; id: number }
  | { type: "rename_recorder"; id: number; name: string }
  | { type: "toggle_recorder"; id: number }
  | { type: "set_recorder_path"; id: number; path: string }
  | { type: "set_recorder_enabled"; id: number; enabled: boolean }
  | { type: "set_recorder_filter"; id: number; text: string }
  | {
      type: "add_script";
      name: string;
      channel: number;
      attached_bus: number | null;
      attached_node: string | null;
    }
  | { type: "set_script_name"; id: number; name: string }
  | { type: "set_script_enabled"; id: number; on: boolean }
  | { type: "remove_script"; id: number }
  | { type: "load_script"; id: number; path: string }
  | { type: "save_script"; id: number; source: string }
  | { type: "save_script_as"; id: number; path: string; source: string }
  | { type: "check_script"; id: number; source: string }
  | { type: "apply_script"; id: number; source: string }
  | { type: "set_spec_tolerance"; value: number }
  | { type: "set_spec_grace"; value: number }
  | { type: "clear_spec" }
  | {
      type: "export";
      kind: string;
      path: string;
      from_us?: number;
      to_us?: number;
    }
  | { type: "clear_trace" }
  | { type: "clear_messages" }
  | { type: "set_all_messages_expanded"; on: boolean }
  | {
      type: "run_panel_action";
      name: string;
      /// Handed to a handler that declares a parameter.
      value?: number;
    }
  | { type: "panel_write_signal"; source: string; value: number }
  | {
      type: "panel_send_frame";
      channel: number;
      id: number;
      extended: boolean;
      data: number[];
      physical?: boolean;
      signals?: Record<string, number>;
    }
  | {
      type: "panel_send_fr_frame";
      bus: number;
      slot: number;
      data: number[];
      physical?: boolean;
      signals?: Record<string, number>;
    }
  | {
      type: "panel_send_eth_frame";
      bus: number;
      frame: string;
      data: number[];
      physical?: boolean;
      signals?: Record<string, number>;
    }
  | {
      type: "panel_send_someip";
      bus: number;
      service: number;
      method: number;
      client: number;
      session: number;
      message_type: number;
      data: number[];
      values?: Record<string, number>;
      texts?: Record<string, string>;
      transport?: "udp" | "tcp";
      host?: string;
      port?: number;
    }
  | { type: "set_message_expanded"; key: string; on: boolean }
  | { type: "open_project"; path: string }
  | { type: "create_sample_project"; parent: string }
  | { type: "set_run_mode"; mode: "simulation" | "replay" }
  | { type: "open_log"; path: string; play?: boolean }
  | { type: "add_replay_folder"; path: string }
  | { type: "add_replay_file"; path: string }
  | { type: "remove_replay_source"; path: string; folder: boolean }
  | { type: "refresh_replay_sources" }
  | { type: "save_project"; path: string | null; panels: unknown[] }
  | { type: "set_sys_var"; namespace: string; name: string; value: number }
  | {
      type: "define_sys_var";
      namespace: string;
      name: string;
      init: number;
      min: number | null;
      max: number | null;
      unit: string;
      comment: string;
      label_sets?: BandSet[];
      band_set_id: string | null;
      old_namespace: string | null;
      old_name: string | null;
    }
  | { type: "delete_sys_var"; namespace: string; name: string }
  | {
      type: "define_band_set";
      id: string;
      name: string;
      bands: Band[];
      old_id?: string | null;
    }
  | { type: "delete_band_set"; id: string }
  | {
      type: "add_value";
      window?: number;
      kind: string;
      ch: number;
      id: number;
      ext: boolean;
      frame?: string;
      name: string;
    }
  | {
      type: "remove_value";
      window?: number;
      kind: string;
      ch: number;
      id: number;
      ext: boolean;
      frame?: string;
      name: string;
    }
  | { type: "clear_values"; window?: number }
  | { type: "add_values_window" }
  | { type: "remove_values_window"; window: number }
  | { type: "rename_values_window"; window: number; name: string }
  | {
      /// Reorder Values rows: the `sig:` key lands before slot `to`.
      type: "move_value_row";
      window?: number;
      key: string;
      to: number;
    }
  | {
      /// Edit one Values row by canonical key.
      type: "configure_value";
      window?: number;
      key: string;
      digits?: number;
      bands?: Band[];
      band_set_id?: string | null;
      bar?: "none" | "range" | "bands";
    }
  | {
      type: "set_values_columns";
      window?: number;
      columns: number;
    }
  | {
      type: "add_state";
      window?: number;
      kind: string;
      ch: number;
      id: number;
      ext: boolean;
      frame?: string;
      name: string;
    }
  | {
      type: "remove_state";
      window?: number;
      kind: string;
      ch: number;
      id: number;
      ext: boolean;
      frame?: string;
      name: string;
    }
  | { type: "clear_state"; window?: number }
  | { type: "add_state_window" }
  | { type: "remove_state_window"; window: number }
  | { type: "rename_state_window"; window: number; name: string }
  | { type: "set_state_window"; window?: number; seconds: number }
  | {
      type: "set_state_rule";
      window?: number;
      kind: string;
      ch: number;
      id: number;
      ext: boolean;
      frame?: string;
      name: string;
      bands: Band[];
      band_set_id?: string | null;
    }
  | {
      type: "clear_state_rule";
      window?: number;
      kind: string;
      ch: number;
      id: number;
      ext: boolean;
      frame?: string;
      name: string;
    }
  | {
      type: "select_signal";
      ch: number;
      id: number;
      ext: boolean;
      name: string;
      read?: boolean;
    }
  | { type: "unselect_signal"; ch: number; id: number; ext: boolean; name: string }
  | {
      type: "select_fr_signal";
      bus: number;
      slot: number;
      name: string;
      read?: boolean;
    }
  | { type: "unselect_fr_signal"; bus: number; slot: number; name: string }
  | {
      type: "select_eth_signal";
      bus: number;
      frame: string;
      name: string;
      read?: boolean;
    }
  | { type: "unselect_eth_signal"; bus: number; frame: string; name: string }
  | {
      type: "select_derived_signal";
      id: string;
      name: string;
      read?: boolean;
    }
  | { type: "unselect_derived_signal"; id: string; name: string }
  | { type: "move_signal"; key: string; to: number }
  | {
      type: "chart_signal";
      key: string;
      action: "values" | "state" | "remove";
    }
  | { type: "attach_hardware"; bus: number; driver: string; index: number }
  | { type: "detach_hardware"; bus: number }
  | { type: "attach_eth_port"; bus: number; device: string }
  | { type: "detach_eth_port"; bus: number }
  | { type: "attach_fr_hardware"; bus: number; index: number }
  | { type: "detach_fr_hardware"; bus: number }
  | { type: "refresh_hardware" }
  | { type: "set_bus_mode"; real: boolean }
  | { type: "add_bus"; kind: "can" | "flexray" | "ethernet" }
  | { type: "remove_bus"; ch: number }
  | { type: "rename_bus"; ch: number; name: string }
  | {
      type: "set_bus_rates";
      ch: number;
      bitrate_kbps: number;
      fd_data_kbps: number;
    }
  | { type: "scan_arxml"; path: string }
  | {
      type: "add_bus_description";
      bus: number;
      kind: string;
      path: string;
      cluster?: string;
    }
  | {
      type: "remove_bus_description";
      bus: number;
      kind: string;
      path: string;
      cluster?: string;
    }
  | { type: "set_node_role"; bus: number; node: string; simulated: boolean }
  | { type: "remove_fr_bus"; bus: number }
  | { type: "remove_eth_bus"; bus: number }
  | { type: "set_entry_active"; ch: number; id: number; on: boolean }
  | { type: "set_entry_cycle"; ch: number; id: number; cycle_us: number }
  | { type: "set_entry_fd"; ch: number; id: number; fd: boolean }
  | { type: "set_entry_brs"; ch: number; id: number; brs: boolean }
  | { type: "set_entry_hex"; ch: number; id: number; text: string }
  | { type: "set_entry_source"; ch: number; id: number; src: TxSource }
  | { type: "clear_entry_source"; ch: number; id: number; name: string }
  | {
      type: "pin_entry_signal";
      ch: number;
      id: number;
      name: string;
      value: number;
    }
  | {
      type: "add_replay_block";
      channel: number;
      name: string;
      path: string;
      node: string | null;
    }
  | {
      type: "set_replay_block";
      id: number;
      channel: number;
      name: string;
      path: string;
      node: string | null;
      ids: [number, boolean][];
    }
  | { type: "set_replay_block_enabled"; id: number; on: boolean }
  | { type: "remove_replay_block"; id: number }
  | {
      /// Clone a replay block as a new disabled "… copy".
      type: "duplicate_replay_block";
      id: number;
    }
  | { type: "add_fr_entry"; bus: number; slot: number }
  | { type: "remove_fr_entry"; bus: number; slot: number }
  | { type: "set_fr_entry_active"; bus: number; slot: number; on: boolean }
  | { type: "set_fr_entry_cycle"; bus: number; slot: number; cycle_us: number }
  | { type: "set_fr_entry_hex"; bus: number; slot: number; text: string }
  | { type: "add_entry"; ch: number; id: number }
  | { type: "remove_entry"; ch: number; id: number }
  | { type: "simulate_bus_nodes"; ch: number }
  | {
      type: "add_trigger";
      kind: string;
      ch?: number;
      id?: number;
      ext?: boolean;
      bus?: number;
      slot?: number;
      signal_key?: string;
    }
  | { type: "set_trigger_enabled"; index: number; on: boolean }
  | { type: "remove_trigger"; index: number }
  | {
      /// Clone rule `index` onto the end; the copy starts disarmed.
      type: "duplicate_trigger";
      index: number;
    }
  | { type: "rearm_triggers" }
  | { type: "rearm_trigger"; index: number }
  | {
      type: "edit_trigger";
      index: number;
      kind: string;
      ch: number;
      id: number;
      ext: boolean;
      signal: string;
      threshold: number;
      rising: boolean;
      bus: number;
      slot: number;
      key: string;
      derived_id: string;
      action: string;
      recorder: number;
      send_ch: number;
      send_id: number;
      sys_var_key: string;
      sys_var_value: number | null;
      script_name: string;
      script_value: number | null;
      send_frame: string;
      send_data: string;
      someip_method?: number;
      someip_client?: number;
      someip_session?: number;
      someip_type?: number;
      cond_someip_method?: number;
      cond_someip_type?: number;
      someip_values?: Record<string, number>;
  someip_transport?: "udp" | "tcp";
  someip_host?: string;
  someip_port?: number;
      offset: number;
      mask: number;
      value: number;
      vlan: number | null;
      cooldown_ms: number;
      max_fires: number;
      pre_frames: number | null;
      post_frames: number | null;
    }
  | {
      type: "set_trigger_limits";
      pre_frames: number;
      post_frames: number;
      marker_cap: number;
    }
  | { type: "set_web_workspace"; rev: number; workspace: unknown }
  | { type: "load_reference"; path: string }
  | { type: "clear_reference" }
  | { type: "shutdown" }
  | { type: "set_derived"; defs: DerivedDef[] }
  | { type: "recompute_derived" };

export interface DebugValue {
  name: string;
  value: string;
}

export interface DebugFrame {
  function: string;
  line: number;
}

export interface DebugView {
  enabled: boolean;
  node: number | null;
  paused: boolean;
  line: number | null;
  function: string | null;
  breakpoints: number[];
  locals: DebugValue[];
  globals: DebugValue[];
  stack: DebugFrame[];
  note: string | null;
}

export type DebugCommand =
  | { action: "arm"; node_id: number; lines: number[] }
  | { action: "set_breakpoints"; lines: number[] }
  | { action: "continue" }
  | { action: "step" }
  | { action: "pause" }
  | { action: "stop" };
