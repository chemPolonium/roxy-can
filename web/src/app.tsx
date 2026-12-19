import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import type { MutableRef } from "preact/hooks";
import type {
  Catalog,
  CatalogChannel,
  CatalogMessage,
  CatalogSignal,
  Command,
  Frame,
  Hardware,
  Message,
  SignalSeries,
  State,
  TriggerEdit,
  TriggerLimits,
  TxEntry,
} from "./types";
import {
  describeError,
  fetchCatalog,
  fetchHardware,
  fetchState,
  sendCommand,
  uploadFile,
} from "./api";
import { triggerDownload } from "./download";
import { filterSignalRows } from "./signalRows";
import { measurementFilterPredicate } from "./measurementFilter";

type FilterableKind = "values" | "state" | "signals" | "trace" | "messages";
import { emptySignalFilter, signalFilterPredicate } from "./signalFilter";
import { emptyFilterGroup, filterActive } from "./filterTree";
import type { FilterNode } from "./filterTree";
import type { SavedFilter } from "./filterLibrary";
import { messageFilterPredicate } from "./messageFilter";
import { statsFilterPredicate } from "./statsFilter";
import {
  buildTriggerFile,
  parseTriggerFile,
  resolveTriggerFile,
  triggerEditOf,
} from "./triggerFile";
import { BusesModal, type DroppedDescription } from "./components/BusesModal";
import { CommandPalette } from "./components/CommandPalette";
import { ContextMenu } from "./components/ContextMenu";
import { ModalHeader } from "./components/ModalHeader";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { UnsavedDialog } from "./components/UnsavedDialog";
import { MenuButton } from "./components/MenuButton";
import type { PaletteCommand } from "./components/CommandPalette";
import { EmptyState } from "./components/EmptyState";
import { EventJumpModal } from "./components/EventJumpModal";
import {
  buildAlignedCsv,
  resolveDerivedSources,
  type DerivedDef,
  type DerivedReference,
} from "./derived";
import { ExportModal } from "./components/ExportModal";
import { fileBrowserOpen, useFileBrowser } from "./components/FileBrowser";
import { GeneratorModal } from "./components/GeneratorModal";
import { HelpModal } from "./components/HelpModal";
import { HistoryBudgetModal } from "./components/HistoryBudgetModal";
import { PagesModal, type PagesFocus } from "./components/PagesModal";
import { TriggersModal } from "./components/TriggersModal";
import { ValueRowModal } from "./components/ValueRowModal";
import { PagePanel } from "./components/PagePanel";
import {
  ReferenceModal,
  type ReferenceColumns,
  type ReferenceData,
} from "./components/ReferenceModal";
import { ReplayChannelMap } from "./components/ReplayChannelMap";
import { replayMapTotals } from "./replayTargets";
import {
  cursorLabels,
  type ChartCursor,
  type ChartSignalAction,
  type SignalView,
} from "./components/SignalChart";
import { SignalPicker } from "./components/SignalPicker";
import type { ChartYMode } from "./chartScale";
import { ScriptsModal } from "./components/ScriptsModal";
import { StateRuleModal } from "./components/StateRuleModal";
import { VariablesModal } from "./components/VariablesModal";
import type { SysVarEdit } from "./components/VariablesModal";
import { TimeJump } from "./components/TimeJump";
import type { TraceJump } from "./components/TraceTable";
import { UiIcon } from "./components/icons";
import { useModalFocus } from "./modalFocus";
import {
  LAYOUTS,
  defaultDock,
  layoutInfo,
  panelsFor,
  panelLabel,
  panelRef,
  panelRefKind,
  parsePanelRef,
  resetLayoutPanels,
  setLayout,
  setRatio,
  showPanel,
  type DockState,
  type LayoutId,
  type PanelId,
} from "./dockLayout";
import { traceQueryPredicate, traceFilterPredicate } from "./traceFilter";
import type { MeasurementFilter, StateRow, ValueRow } from "./types";
import {
  catalogSignalCommand,
  catalogSignalSpec,
  findCatalogSignal,
  parseReadSignals,
  readSpecCommand,
  type ReadSignalSpec,
} from "./readSignals";
import {
  applyTheme,
  loadTheme,
  palette,
  saveTheme,
  type Theme,
} from "./theme";
import {
  DEFAULT_TRACE_COLUMNS,
  loadTraceColumns,
  parseTraceColumns,
  saveTraceColumns,
  type TraceColumnPrefs,
} from "./traceLayout";
import {
  activePanelPage,
  addPanelPageFromFile,
  defaultPanelBook,
  exportPanelFile,
  importPanelFile,
  panelBookFromProject,
  movePanelPage,
  panelSetpointTarget,
  type PanelBook,
  type PanelSetpoint,
  type PanelToggle,
} from "./panelPage";
import {
  clampPanelNumber,
  findPanelSysVar,
  panelSourceOptions,
  runningPanelActions,
  type PanelActionContext,
  type PanelFrameDef,
  type PanelView,
  type PanelWriteTarget,
} from "./panelBinding";

import {
  HISTORY_BUDGET_KEY,
  appendSignalPoints,
  signalDisplayCap,
  TRACE_CAP,
  VIEW_KEY,
  baseName,
  clamp,
  globalShortcutsBlocked,
  loadLocalRecentProjects,
  loadView,
  mapReferenceColumns,
  normalizeView,
  saveLocalRecentProjects,
  shortDateTime,
  shortSize,
  type DockDrag,
  type GraphicSeriesSelection,
  type MessageViewState,
  type ReferenceRun,
  type SavedWorkspace,
  type ShellMode,
  type SignalViewState,
  type TraceViewState,
} from "./app/support";
import { createPanelRenderers } from "./app/panels";
import { HostStatus, ReplayBar, StatsBar } from "./app/StatsBar";

/// Filtered Trace rows plus the inputs that produced them; a render reuses
/// `result` only when every input is unchanged.
interface VisibleRowsCacheEntry {
  rows: Frame[];
  query: string;
  bus: string;
  viewFilter: FilterNode | null;
  measurementFilter: MeasurementFilter | null;
  enabled: boolean;
  result: Frame[];
}

interface PendingUnsavedAction {
  title: string;
  message: string;
  saveLabel?: string;
  discardLabel?: string;
  proceed: () => unknown;
}

export function App() {
  const pickHost = useFileBrowser();
  const [state, setState] = useState<State | null>(null);
  const [traceRows, setTraceRows] = useState<Frame[]>([]);
  const [traceEpoch, setTraceEpoch] = useState(0);
  const traceRef = useRef<{
    epoch: number | null;
    seq: number;
    rows: Frame[];
  }>({ epoch: null, seq: 0, rows: [] });
  const [signals, setSignals] = useState<SignalSeries[]>([]);
  const [readSignals, setReadSignals] = useState<ReadSignalSpec[]>([]);
  const signalRef = useRef<{
    epoch: number | null;
    since: number;
    series: SignalSeries[];
  }>({ epoch: null, since: 0, series: [] });
  const stateMetaRef = useRef<{
    stateRev: number | null;
    configRev: number | null;
    workspaceRev: number | null;
    referenceRev: number | null;
  }>({ stateRev: null, configRev: null, workspaceRev: null, referenceRev: null });
  const clientIdRef = useRef("");
  if (!clientIdRef.current) {
    clientIdRef.current =
      typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
        ? crypto.randomUUID()
        : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
  }
  const visiblePanelsRef = useRef("");
  const [online, setOnline] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [savedView] = useState(loadView);
  const [query, setQuery] = useState("");
  const [traceBus, setTraceBus] = useState<string>("all");
  const [messageBus, setMessageBus] = useState<string>("all");
  const [traceFilter, setTraceFilter] = useState<FilterNode>(
    () => savedView.filters?.trace ?? emptyFilterGroup(),
  );
  const [panelQuery, setPanelQuery] = useState("");
  const [messageQuery, setMessageQuery] = useState("");
  const [valuesQuery, setValuesQuery] = useState("");
  const [signalsQuery, setSignalsQuery] = useState("");
  const [stateQuery, setStateQuery] = useState("");
  const [valuesFilter, setValuesFilter] = useState<FilterNode>(
    () => savedView.filters?.values ?? emptySignalFilter(),
  );
  const [signalsFilter, setSignalsFilter] = useState<FilterNode>(
    () => savedView.filters?.signals ?? emptySignalFilter(),
  );
  const [stateFilter, setStateFilter] = useState<FilterNode>(
    () => savedView.filters?.state ?? emptySignalFilter(),
  );
  const [statsFilter, setStatsFilter] = useState<FilterNode>(
    () => savedView.filters?.stats ?? emptyFilterGroup(),
  );
  const [messageFilter, setMessageFilter] = useState<FilterNode>(
    () => savedView.filters?.message ?? emptyFilterGroup(),
  );
  const [filterLibrary, setFilterLibrary] = useState<SavedFilter[]>(
    () => savedView.filterLibrary ?? [],
  );
  const [measurementFilters, setMeasurementFilters] = useState<
    MeasurementFilter[]
  >(() => savedView.measurementFilters ?? []);
  const [recorderFilters, setRecorderFilters] = useState<
    Record<string, string>
  >(() => savedView.recorderFilters ?? {});
  const [windowFilters, setWindowFilters] = useState<Record<string, string>>(
    () => savedView.windowFilters ?? {},
  );
  const [windowEnabled, setWindowEnabled] = useState<Record<string, boolean>>(
    () => savedView.windowEnabled ?? {},
  );
  const [traceInstances, setTraceInstances] = useState<{ id: number; name: string }[]>(
    () =>
      savedView.traceInstances?.length
        ? savedView.traceInstances
        : [{ id: 1, name: "Trace 1" }],
  );
  const [messageInstances, setMessageInstances] = useState<
    { id: number; name: string }[]
  >(() =>
    savedView.messageInstances?.length
      ? savedView.messageInstances
      : [{ id: 1, name: "Messages 1" }],
  );
  const firstTraceId = traceInstances[0]?.id ?? 0;
  const firstMessageId = messageInstances[0]?.id ?? 0;
  const [extraTraceViews, setExtraTraceViews] = useState<
    Record<number, TraceViewState>
  >(() => savedView.extraTraceViews ?? {});
  const [extraMessageViews, setExtraMessageViews] = useState<
    Record<number, MessageViewState>
  >(() => savedView.extraMessageViews ?? {});
  const [extraSignalViews, setExtraSignalViews] = useState<
    Record<number, SignalViewState>
  >(() => savedView.extraSignalViews ?? {});
  const [extraGraphicYModes, setExtraGraphicYModes] = useState<
    Record<number, Record<string, ChartYMode>>
  >(() => savedView.extraGraphicYModes ?? {});
  const [graphicInstances, setGraphicInstances] = useState<
    { id: number; name: string }[]
  >(() =>
    savedView.graphicInstances?.length
      ? savedView.graphicInstances
      : [{ id: 1, name: "Graphic 1" }],
  );
  const firstGraphicId = graphicInstances[0]?.id ?? 1;
  const [graphicViews, setGraphicViews] = useState<
    Record<number, SignalView>
  >(() => {
    const saved = savedView.graphicViews ?? {};
    const seed = savedView.signalView ?? { windowS: 30, endS: null };
    const next = { ...saved };
    for (const instance of graphicInstances) {
      if (instance.id !== graphicInstances[0]?.id && !(instance.id in next)) {
        next[instance.id] = { ...seed };
      }
    }
    return next;
  });
  const [graphicCursors, setGraphicCursors] = useState<
    Record<number, ChartCursor[]>
  >(() => savedView.graphicCursors ?? {});
  const [graphicSeries, setGraphicSeries] = useState<
    Record<number, GraphicSeriesSelection>
  >(() => savedView.graphicSeries ?? {});
  const [pickerGraphicWindow, setPickerGraphicWindow] = useState(firstGraphicId);
  const adoptedInitialSeries = useRef(false);
  const pendingGraphicSubscriptions = useRef(new Set<string>());
  const [writeKind, setWriteKind] = useState("all");
  const [writeQuery, setWriteQuery] = useState("");
  const [shellMode, setShellMode] = useState<ShellMode>(
    savedView.shellMode ?? "standard",
  );
  const [dock, setDock] = useState<DockState>(
    savedView.dock ?? defaultDock(),
  );
  const [panelBook, setPanelBook] = useState<PanelBook>(defaultPanelBook());
  const activePage = activePanelPage(panelBook);
  const [panelEditing, setPanelEditing] = useState(false);
  const [pageMenu, setPageMenu] = useState<{
    id: string;
    x: number;
    y: number;
  } | null>(null);
  const [pageMenuMode, setPageMenuMode] = useState<"menu" | "move">("menu");
  const [pageRename, setPageRename] = useState<{
    id: string;
    name: string;
  } | null>(null);
  const [pageConfirmDelete, setPageConfirmDelete] = useState<string | null>(null);
  const [pageOverflow, setPageOverflow] = useState({
    left: false,
    right: false,
  });
  const pageSwitchRef = useRef<HTMLDivElement>(null);
  const pageImportInput = useRef<HTMLInputElement>(null);
  // Panel pages only enter the project on Save, so their edits are dirty even
  // when the core's project flag is still clean.
  const [panelDirty, setPanelDirty] = useState(false);
  const dirty = Boolean(state?.dirty) || panelDirty;
  const [pendingUnsaved, setPendingUnsaved] =
    useState<PendingUnsavedAction | null>(null);
  const [unsavedBusy, setUnsavedBusy] = useState(false);
  const [unsavedError, setUnsavedError] = useState("");
  const [pendingDescription, setPendingDescription] =
    useState<DroppedDescription | null>(null);
  const [maximizedSlot, setMaximizedSlot] = useState<number | null>(null);
  const [focusedSlot, setFocusedSlot] = useState(0);
  const [dockDrag, setDockDrag] = useState<DockDrag>(null);
  const [signalOverlay, setSignalOverlay] = useState(
    savedView.overlay ?? false,
  );
  const [sessionOpen, setSessionOpen] = useState(false);
  const [localRecentProjects, setLocalRecentProjects] = useState<string[]>(
    loadLocalRecentProjects,
  );
  const [allMessagesExpanded, setAllMessagesExpanded] = useState(false);
  const [replayForS, setReplayForS] = useState(5);
  const [replayTo, setReplayTo] = useState("");
  const [helpOpen, setHelpOpen] = useState(false);
  const [historyBudgetOpen, setHistoryBudgetOpen] = useState(false);
  const historyBudgetSynced = useRef(false);
  const [pagesOpen, setPagesOpen] = useState(false);
  const [pagesFocus, setPagesFocus] = useState<PagesFocus | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [valuesPicker, setValuesPicker] = useState<number | null>(null);
  const [statePicker, setStatePicker] = useState<number | null>(null);
  const [pendingNewPanel, setPendingNewPanel] = useState<
    "values" | "state" | null
  >(null);
  const [scriptsOpen, setScriptsOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const [exportKind, setExportKind] = useState("trace");
  const [stateRule, setStateRule] = useState<{
    window: number;
    row: StateRow;
  } | null>(null);
  const [valueStyle, setValueStyle] = useState<{
    window: number;
    row: ValueRow;
  } | null>(null);
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  const [catalogLoading, setCatalogLoading] = useState(false);
  const [catalogError, setCatalogError] = useState("");
  const [catalogKey, setCatalogKey] = useState("");
  const catalogKeyRef = useRef("");
  const [busesOpen, setBusesOpen] = useState(false);
  const [generatorOpen, setGeneratorOpen] = useState(false);
  const [triggersOpen, setTriggersOpen] = useState(false);
  const [sysvarsOpen, setSysvarsOpen] = useState(false);
  const [hardware, setHardware] = useState<Hardware | null>(null);
  const [hardwareLoading, setHardwareLoading] = useState(false);
  const [hardwareError, setHardwareError] = useState("");

  const [theme, setTheme] = useState<Theme>(loadTheme);
  const [confirmExit, setConfirmExit] = useState(false);
  const [signalView, setSignalView] = useState<SignalView>(
    savedView.signalView ?? { windowS: 30, endS: null },
  );
  const [chartCursors, setChartCursors] = useState<ChartCursor[]>(
    savedView.cursors ?? [],
  );
  const [chartYModes, setChartYModes] = useState<Record<string, ChartYMode>>(
    savedView.yModes ?? {},
  );
  const [derivedReads, setDerivedReads] = useState<{ id: string; name: string }[]>(
    savedView.derivedReads ?? [],
  );
  const [toast, setToast] = useState("");
  const [globalMenu, setGlobalMenu] = useState<{ x: number; y: number } | null>(
    null,
  );
  const [triggerImportError, setTriggerImportError] = useState("");
  // Action/file/command failures stay above the workspace until dismissed;
  // the status-bar toast is reserved for short confirmations.
  const [appFailure, setAppFailure] = useState<{
    message: string;
    openWrite: boolean;
  } | null>(null);
  useModalFocus();
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [timeJumpOpen, setTimeJumpOpen] = useState(false);
  const [traceJump, setTraceJump] = useState<TraceJump | null>(null);
  const [traceColumns, setTraceColumns] = useState(loadTraceColumns);
  const [messageColumns, setMessageColumns] = useState<unknown>(undefined);
  const [statsColumns, setStatsColumns] = useState<unknown>(undefined);

  const defaultTraceView = (): TraceViewState => ({
    query: "",
    bus: "all",
    filter: emptyFilterGroup(),
    columns: DEFAULT_TRACE_COLUMNS,
  });
  const defaultMessageView = (): MessageViewState => ({
    query: "",
    bus: "all",
    filter: emptyFilterGroup(),
    columns: undefined,
  });
  const traceViewFor = (window: number): TraceViewState =>
    window === firstTraceId
      ? {
          query,
          bus: traceBus,
          filter: traceFilter,
          columns: traceColumns,
        }
      : (extraTraceViews[window] ?? defaultTraceView());
  const messageViewFor = (window: number): MessageViewState =>
    window === firstMessageId
      ? {
          query: messageQuery,
          bus: messageBus,
          filter: messageFilter,
          columns: messageColumns,
        }
      : (extraMessageViews[window] ?? defaultMessageView());
  const updateTraceView = (window: number, patch: Partial<TraceViewState>) => {
    if (window === firstTraceId) {
      if (patch.query !== undefined) setQuery(patch.query);
      if (patch.bus !== undefined) setTraceBus(patch.bus);
      if (patch.filter !== undefined) setTraceFilter(patch.filter);
      if (patch.columns !== undefined) {
        setTraceColumns(patch.columns as TraceColumnPrefs);
      }
      return;
    }
    setExtraTraceViews((old) => ({
      ...old,
      [window]: { ...(old[window] ?? defaultTraceView()), ...patch },
    }));
  };
  const updateMessageView = (
    window: number,
    patch: Partial<MessageViewState>,
  ) => {
    if (window === firstMessageId) {
      if (patch.query !== undefined) setMessageQuery(patch.query);
      if (patch.bus !== undefined) setMessageBus(patch.bus);
      if (patch.filter !== undefined) setMessageFilter(patch.filter);
      if (patch.columns !== undefined) setMessageColumns(patch.columns);
      return;
    }
    setExtraMessageViews((old) => ({
      ...old,
      [window]: { ...(old[window] ?? defaultMessageView()), ...patch },
    }));
  };
  const [traceAtTop, setTraceAtTop] = useState(true);
  const [traceNewCount, setTraceNewCount] = useState(0);
  const traceTopRef = useRef<(() => void) | null>(null);
  const visibleRowsCache = useRef(new Map<number, VisibleRowsCacheEntry>());
  const [explorerOpen, setExplorerOpen] = useState(false);
  const [reference, setReference] = useState<ReferenceRun | null>(null);
  const [extraReferences, setExtraReferences] = useState<
    Record<number, ReferenceRun | null>
  >({});
  const [referenceOpen, setReferenceOpen] = useState(false);
  const [referenceWindow, setReferenceWindow] = useState(firstGraphicId);

  const defaultSignalView = (): SignalViewState => ({
    query: "",
    filter: emptySignalFilter(),
  });
  const signalViewFor = (window: number): SignalViewState =>
    window === firstGraphicId
      ? { query: signalsQuery, filter: signalsFilter }
      : (extraSignalViews[window] ?? defaultSignalView());
  const updateSignalView = (window: number, patch: Partial<SignalViewState>) => {
    if (window === firstGraphicId) {
      if (patch.query !== undefined) setSignalsQuery(patch.query);
      if (patch.filter !== undefined) setSignalsFilter(patch.filter);
      return;
    }
    setExtraSignalViews((old) => ({
      ...old,
      [window]: { ...(old[window] ?? defaultSignalView()), ...patch },
    }));
  };
  const yModesFor = (window: number): Record<string, ChartYMode> =>
    window === firstGraphicId
      ? chartYModes
      : (extraGraphicYModes[window] ?? {});
  const setYModeFor = (window: number, key: string, mode: ChartYMode) => {
    if (window === firstGraphicId) {
      setChartYModes((current) => ({ ...current, [key]: mode }));
      return;
    }
    setExtraGraphicYModes((old) => ({
      ...old,
      [window]: { ...(old[window] ?? {}), [key]: mode },
    }));
  };
  const referenceFor = (window: number): ReferenceRun | null => {
    const ref =
      window === firstGraphicId
        ? reference
        : (extraReferences[window] ?? null);
    return ref
      ? { ...ref, series: mapReferenceColumns(ref.columns, chartSeriesFor(window)) }
      : null;
  };
  const setReferenceFor = (window: number, value: ReferenceRun | null) => {
    if (window === firstGraphicId) {
      setReference(value);
      return;
    }
    setExtraReferences((old) => ({ ...old, [window]: value }));
  };
  const [derivedDefs, setDerivedDefs] = useState<DerivedDef[]>([]);
  const [variablesTab, setVariablesTab] = useState<"values" | "computed">(
    "values",
  );
  const [derivedRule, setDerivedRule] = useState<DerivedDef | null>(null);
  const [eventOpen, setEventOpen] = useState(false);
  const [workspaceHydrated, setWorkspaceHydrated] = useState(false);
  const appliedWorkspaceRev = useRef(-1);
  const appliedPanelPages = useRef("");
  const appliedReferenceRev = useRef(-1);
  const appliedReferenceWindow = useRef(firstGraphicId);
  const workspaceRef = useRef<HTMLDivElement>(null);
  const sideRef = useRef<HTMLDivElement>(null);
  const savedCursorIds = [
    ...(savedView.cursors ?? []).map((cursor) => cursor.id),
    ...Object.values(savedView.graphicCursors ?? {}).flatMap((cursors) =>
      cursors.map((cursor) => cursor.id),
    ),
  ];
  const chartCursorSeq = useRef(Math.max(0, ...savedCursorIds) + 1);
  const traceJumpSeq = useRef(0);
  /// Filled in by each Graphic; the page-header camera button calls its own
  /// instance rather than whichever chart happened to mount last.
  const chartExportRefs = useRef<
    Record<number, MutableRef<(() => void) | null>>
  >({});
  const chartExportRefFor = (window: number) => {
    const refs = chartExportRefs.current;
    if (!refs[window]) refs[window] = { current: null };
    return refs[window];
  };
  const toastTimer = useRef<number | null>(null);
  const lastStatus = useRef("");
  const statusReady = useRef(false);
  const lastPhase = useRef("");
  const lastOnline = useRef<boolean | null>(null);
  const connectedOnce = useRef(false);
  const chartPalette = palette(theme);

  const showToast = (message: string) => {
    if (!message) return;
    if (toastTimer.current !== null) window.clearTimeout(toastTimer.current);
    setToast(message);
    toastTimer.current = window.setTimeout(() => {
      setToast("");
      toastTimer.current = null;
    }, 2600);
  };

  const reportFailure = (message: string, openWrite = false) => {
    const text = message.trim();
    if (!text) return;
    setAppFailure({ message: text, openWrite });
  };

  const dismissFailure = () => setAppFailure(null);

  const panelContentSignature = (book: PanelBook) =>
    book.pages.map((page) => exportPanelFile(page)).join("\n");

  const updatePanelBook = (book: PanelBook) => {
    if (panelContentSignature(book) !== panelContentSignature(panelBook)) {
      setPanelDirty(true);
    }
    setPanelBook(book);
  };

  const applyWorkspace = (raw: unknown) => {
    if (!raw || typeof raw !== "object") {
      setShellMode("standard");
      setDock(defaultDock());
      setFocusedSlot(0);
      setMaximizedSlot(null);
      setSignalOverlay(false);
      setSignalView({ windowS: 30, endS: null });
      setChartCursors([]);
      setReadSignals([]);
      setDerivedReads([]);
      setTraceColumns(DEFAULT_TRACE_COLUMNS);
      setMessageColumns(undefined);
      setStatsColumns(undefined);
      setPanelBook(defaultPanelBook());
      setPanelDirty(false);
      setTraceFilter(emptyFilterGroup());
      setValuesFilter(emptySignalFilter());
      setSignalsFilter(emptySignalFilter());
      setStateFilter(emptySignalFilter());
      setMessageFilter(emptyFilterGroup());
      setStatsFilter(emptyFilterGroup());
      setFilterLibrary([]);
      setMeasurementFilters([]);
      setRecorderFilters({});
      setWindowFilters({});
      setWindowEnabled({});
      setTraceInstances([{ id: 1, name: "Trace 1" }]);
      setMessageInstances([{ id: 1, name: "Messages 1" }]);
      setExtraTraceViews({});
      setExtraMessageViews({});
      setExtraSignalViews({});
      setExtraGraphicYModes({});
      setExtraReferences({});
      setReferenceWindow(1);
      setGraphicInstances([{ id: 1, name: "Graphic 1" }]);
      setGraphicViews({});
      setGraphicCursors({});
      setGraphicSeries({});
      setPickerGraphicWindow(1);
      adoptedInitialSeries.current = false;
      pendingGraphicSubscriptions.current.clear();
      chartCursorSeq.current = 1;
      return;
    }
    const saved = raw as SavedWorkspace;
    const view = normalizeView(saved);
    setShellMode(view.shellMode ?? "standard");
    setDock(view.dock ?? defaultDock());
    setFocusedSlot(0);
    setMaximizedSlot(null);
    if (typeof view.overlay === "boolean") setSignalOverlay(view.overlay);
    if (view.signalView) setSignalView(view.signalView);
    if (view.cursors) {
      setChartCursors(view.cursors);
    }
    const extraCursors = Object.values(view.graphicCursors ?? {}).flatMap(
      (cursors) => cursors,
    );
    chartCursorSeq.current =
      Math.max(
        0,
        ...(view.cursors ?? []).map((cursor) => cursor.id),
        ...extraCursors.map((cursor) => cursor.id),
      ) + 1;
    if (view.filters) {
      setTraceFilter(view.filters.trace);
      setValuesFilter(view.filters.values);
      setSignalsFilter(view.filters.signals);
      setStateFilter(view.filters.state);
      setMessageFilter(view.filters.message);
      setStatsFilter(view.filters.stats);
    }
    if (view.filterLibrary) setFilterLibrary(view.filterLibrary);
    setMeasurementFilters(view.measurementFilters ?? []);
    setRecorderFilters(view.recorderFilters ?? {});
    setWindowFilters(view.windowFilters ?? {});
    setWindowEnabled(view.windowEnabled ?? {});
    setTraceInstances(
      view.traceInstances?.length
        ? view.traceInstances
        : [{ id: 1, name: "Trace 1" }],
    );
    setMessageInstances(
      view.messageInstances?.length
        ? view.messageInstances
        : [{ id: 1, name: "Messages 1" }],
    );
    setExtraTraceViews(view.extraTraceViews ?? {});
    setExtraMessageViews(view.extraMessageViews ?? {});
    setExtraSignalViews(view.extraSignalViews ?? {});
    setExtraGraphicYModes(view.extraGraphicYModes ?? {});
    setExtraReferences({});
    const loadedGraphics = view.graphicInstances?.length
      ? view.graphicInstances
      : [{ id: 1, name: "Graphic 1" }];
    setReferenceWindow(loadedGraphics[0]?.id ?? 1);
    setGraphicInstances(loadedGraphics);
    const loadedViews = { ...(view.graphicViews ?? {}) };
    const viewSeed = view.signalView ?? { windowS: 30, endS: null };
    for (const instance of loadedGraphics) {
      if (instance.id !== loadedGraphics[0]?.id && !(instance.id in loadedViews)) {
        loadedViews[instance.id] = { ...viewSeed };
      }
    }
    setGraphicViews(loadedViews);
    setGraphicCursors(view.graphicCursors ?? {});
    setGraphicSeries(view.graphicSeries ?? {});
    setPickerGraphicWindow(loadedGraphics[0]?.id ?? 1);
    adoptedInitialSeries.current = false;
    pendingGraphicSubscriptions.current.clear();
    const columns = parseTraceColumns(saved.traceColumns);
    if (columns) setTraceColumns(columns);
    setMessageColumns(saved.messageColumns);
    setStatsColumns(saved.statsColumns);
    const savedReads = parseReadSignals(saved.readSignals);
    setReadSignals(savedReads);
    setDerivedReads(view.derivedReads ?? []);
    setPanelBook(defaultPanelBook());
    setPanelDirty(false);
    for (const spec of savedReads) void run(readSpecCommand(spec));
    for (const spec of view.derivedReads ?? []) {
      void run({
        type: "select_derived_signal",
        id: spec.id,
        name: spec.name,
        read: true,
      });
    }
  };

  // A project load bumps the revision once; adopt its workspace then, but
  // leave the local view alone on the first (untitled) snapshot.
  useEffect(() => {
    if (!state) return;
    const rev = state.workspaceRev ?? 0;
    if (rev === appliedWorkspaceRev.current) {
      setWorkspaceHydrated(true);
      return;
    }
    appliedWorkspaceRev.current = rev;
    if (rev > 0) applyWorkspace(state.workspace);
    setWorkspaceHydrated(true);
  }, [state?.workspaceRev]);

  const panelPagesSignature = useMemo(
    () => JSON.stringify(state?.panelPages ?? []),
    [state?.panelPages],
  );

  // Panel pages belong to the project file. Replace the whole book on every
  // project load (including an empty project) instead of merging local pages
  // into it; a local draft must never leak into another project.
  useEffect(() => {
    if (!workspaceHydrated || !state?.projectPath) return;
    const key = `${state.projectPath}|${panelPagesSignature}`;
    if (appliedPanelPages.current === key) return;
    appliedPanelPages.current = key;
    const book = panelBookFromProject(state.panelPages ?? []);
    for (const page of book.pages) {
      for (const widget of page.widgets) {
        const raw = widget as {
          bands?: unknown;
          cuts?: unknown;
          colors?: unknown;
        };
        delete raw.bands;
        delete raw.cuts;
        delete raw.colors;
      }
    }
    setPanelBook(book);
    setPanelDirty(false);
  }, [workspaceHydrated, state?.projectPath, panelPagesSignature]);

  // The core owns the derived list; mirror it for the editor.
  const derivedSignature = useMemo(
    () => JSON.stringify(state?.derived ?? []),
    [state?.derived],
  );
  useEffect(() => {
    if (!state) return;
    setDerivedDefs(state.derived ?? []);
  }, [derivedSignature, state?.workspaceRev]);

  useEffect(() => {
    setDerivedReads((old) =>
      old
        .map((entry) => {
          const def = derivedDefs.find((candidate) => candidate.id === entry.id);
          return def ? { id: def.id, name: def.name } : null;
        })
        .filter((entry): entry is { id: string; name: string } => !!entry),
    );
  }, [derivedDefs]);

  // Everything a computed expression may reference: the whole catalog plus
  // the computed channels already defined. This is independent of what the
  // Signals tab happens to plot.
  const derivedReferences = useMemo<DerivedReference[]>(() => {
    const refs: DerivedReference[] = [];
    for (const channel of catalog?.channels ?? []) {
      for (const message of channel.messages) {
        for (const signal of message.signals) {
          refs.push({
            key: signal.key,
            name: signal.name,
            bus: channel.name,
            frame:
              channel.kind === "can"
                ? message.name
                : channel.kind === "fr"
                  ? `slot${message.id}`
                  : (message.frame ?? message.name),
            frameId:
              channel.kind === "can"
                ? `0x${message.id
                    .toString(16)
                    .toUpperCase()
                    .padStart(message.extended ? 8 : 3, "0")}`
                : undefined,
          });
        }
      }
    }
    for (const definition of derivedDefs) {
      refs.push({
        key: `derived:${definition.id}`,
        name: definition.name,
        bus: "derived",
      });
    }
    return refs;
  }, [catalog, derivedDefs]);

  // Keep the backend copy warm so a save carries the current tabs, cursors,
  // splitters and Trace columns.
  const workspaceView = useMemo(
    () => ({
      shellMode,
      dock,
      overlay: signalOverlay,
      signalView,
      cursors: chartCursors,
      traceColumns,
      messageColumns,
      statsColumns,
      readSignals,
      filters: {
        values: valuesFilter,
        message: messageFilter,
        trace: traceFilter,
        signals: signalsFilter,
        state: stateFilter,
        stats: statsFilter,
      },
      filterLibrary,
      measurementFilters,
      recorderFilters,
      windowFilters,
      windowEnabled,
      traceInstances,
      messageInstances,
      extraTraceViews,
      extraMessageViews,
      extraSignalViews,
      extraGraphicYModes,
      graphicInstances,
      graphicViews,
      graphicCursors,
      graphicSeries,
    }),
    [
      shellMode,
      dock,
      signalOverlay,
      signalView,
      chartCursors,
      traceColumns,
      messageColumns,
      statsColumns,
      readSignals,
      valuesFilter,
      messageFilter,
      traceFilter,
      signalsFilter,
      stateFilter,
      statsFilter,
      filterLibrary,
      measurementFilters,
      recorderFilters,
      windowFilters,
      windowEnabled,
      traceInstances,
      messageInstances,
      extraTraceViews,
      extraMessageViews,
      extraSignalViews,
      extraGraphicYModes,
      graphicInstances,
      graphicViews,
      graphicCursors,
      graphicSeries,
    ],
  );

  useEffect(() => {
    if (!workspaceHydrated || !state) return;
    const timer = window.setTimeout(() => {
      void sendCommand({
        type: "set_web_workspace",
        rev: state.workspaceRev ?? 0,
        workspace: workspaceView,
      }).catch(() => {});
    }, 350);
    return () => window.clearTimeout(timer);
  }, [workspaceHydrated, state?.workspaceRev, workspaceView]);

  // A reference decoded by the core replaces the CSV reference; clearing it
  // in the core (or loading a new log) bumps the revision.
  useEffect(() => {
    if (!state) return;
    const rev = state.referenceRev ?? 0;
    if (rev === appliedReferenceRev.current) return;
    appliedReferenceRev.current = rev;
    if (rev <= 0) return;
    if (!state.reference) {
      setReferenceFor(appliedReferenceWindow.current, null);
      return;
    }
    const target = referenceWindow;
    appliedReferenceWindow.current = target;
    const columns: ReferenceColumns = {};
    for (const signal of state.reference.signals) {
      columns[`${signal.bus}:${signal.name}`] = signal.points;
    }
    setReferenceFor(target, {
      name: state.reference.name,
      offsetS: 0,
      columns,
      series: mapReferenceColumns(columns, chartSeriesFor(target)),
    });
    showToast(`Reference ${state.reference.name} loaded`);
  }, [state?.referenceRev]);

  useEffect(() => {
    applyTheme(theme);
    saveTheme(theme);
  }, [theme]);

  useEffect(() => {
    const path = state?.projectPath;
    if (!path) return;
    setLocalRecentProjects((old) => {
      if (old[0] === path) return old;
      const next = [path, ...old.filter((known) => known !== path)].slice(
        0,
        8,
      );
      saveLocalRecentProjects(next);
      return next;
    });
  }, [state?.projectPath]);

  // Transport changes deserve a message even though the status line keeps
  // showing the bus state rather than the command result.
  useEffect(() => {
    if (!state) return;
    const phase = !state.measuring
      ? "Stopped"
      : state.tracePaused
        ? "Paused"
        : "Running";
    const previous = lastPhase.current;
    lastPhase.current = phase;
    if (!previous || previous === phase) return;
    if (phase !== "Running") showToast(phase);
    else showToast(previous === "Paused" ? "Resumed" : "Started");
  }, [state?.measuring, state?.tracePaused]);

  useEffect(() => {
    const status = state?.status?.trim() ?? "";
    if (!status || status === lastStatus.current) return;
    lastStatus.current = status;
    // The first snapshot only restores state; it is not a new command result.
    if (!statusReady.current) {
      statusReady.current = true;
      return;
    }
    // The transport effect above already announces these words.
    if (/^(stopped|paused|running)$/i.test(status)) return;
    showToast(status);
  }, [state?.status]);

  useEffect(() => {
    const previous = lastOnline.current;
    lastOnline.current = online;
    if (previous === null) return;
    // The boot poll turns the link on for the first time; that is not a
    // recovery, so only later transitions are worth announcing.
    if (!connectedOnce.current) {
      connectedOnce.current = online;
      return;
    }
    if (previous === online) return;
    showToast(
      online ? "Connection restored" : "Connection to the bus core lost — retrying…",
    );
  }, [online]);

  useEffect(
    () => () => {
      if (toastTimer.current !== null) window.clearTimeout(toastTimer.current);
    },
    [],
  );

  const syncPageOverflow = () => {
    const el = pageSwitchRef.current;
    if (!el) {
      setPageOverflow({ left: false, right: false });
      return;
    }
    const left = el.scrollLeft > 1;
    const right = el.scrollLeft + el.clientWidth < el.scrollWidth - 1;
    setPageOverflow((old) =>
      old.left === left && old.right === right ? old : { left, right },
    );
  };

  useEffect(() => {
    const el = pageSwitchRef.current;
    if (!el) return;
    syncPageOverflow();
    const onScroll = () => syncPageOverflow();
    el.addEventListener("scroll", onScroll, { passive: true });
    const observer = new ResizeObserver(syncPageOverflow);
    observer.observe(el);
    window.addEventListener("resize", syncPageOverflow);
    return () => {
      el.removeEventListener("scroll", onScroll);
      observer.disconnect();
      window.removeEventListener("resize", syncPageOverflow);
    };
  }, []);

  useEffect(() => {
    const el = pageSwitchRef.current;
    if (!el) return;
    if (shellMode === "panel") {
      const active = el.querySelector<HTMLElement>(
        `[data-page-id="${activePage.id}"]`,
      );
      if (active) {
        const target =
          active.offsetLeft - (el.clientWidth - active.offsetWidth) / 2;
        el.scrollTo({ left: Math.max(0, target), behavior: "smooth" });
      }
    } else {
      el.scrollTo({ left: 0, behavior: "smooth" });
    }
    const frame = window.requestAnimationFrame(syncPageOverflow);
    return () => window.cancelAnimationFrame(frame);
  }, [activePage.id, panelBook.pages.length, pageRename, shellMode]);

  useEffect(() => {
    if (maximizedSlot === null) return;
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // A menu opened inside the maximized page owns the first Escape.
      if (document.querySelector(".row-menu, .modal-backdrop")) {
        return;
      }
      setMaximizedSlot(null);
    };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [maximizedSlot]);

  useEffect(() => {
    saveTraceColumns(traceColumns);
  }, [traceColumns]);

  useEffect(() => {
    try {
      localStorage.setItem(
        VIEW_KEY,
        JSON.stringify({
          shellMode,
          dock,
          overlay: signalOverlay,
          signalView,
          yModes: chartYModes,
          derivedReads,
          cursors: chartCursors,
          filters: {
            values: valuesFilter,
            message: messageFilter,
            trace: traceFilter,
            signals: signalsFilter,
            state: stateFilter,
            stats: statsFilter,
          },
          filterLibrary,
          measurementFilters,
          recorderFilters,
          windowFilters,
          windowEnabled,
          traceInstances,
          messageInstances,
          extraTraceViews,
          extraMessageViews,
          extraSignalViews,
          extraGraphicYModes,
          graphicInstances,
          graphicViews,
          graphicCursors,
          graphicSeries,
        }),
      );
    } catch {
      // Same fallback as the splitter layout.
    }
  }, [
    shellMode,
    dock,
    signalOverlay,
    signalView,
    chartYModes,
    derivedReads,
    chartCursors,
    valuesFilter,
    messageFilter,
    traceFilter,
    signalsFilter,
    stateFilter,
    statsFilter,
    filterLibrary,
    measurementFilters,
    recorderFilters,
    windowFilters,
    windowEnabled,
    traceInstances,
    messageInstances,
    extraTraceViews,
    extraMessageViews,
    extraSignalViews,
    extraGraphicYModes,
    graphicInstances,
    graphicViews,
    graphicCursors,
    graphicSeries,
  ]);

  // Dynamic state sections for panels that are not mounted on screen are
  // omitted by the server. Modals that list Values/State instances ask for
  // those sections too even when no such slot is currently visible.
  const visiblePanels = new Set<string>();
  if (shellMode !== "panel") {
    for (const panel of panelsFor(dock)) visiblePanels.add(panelRefKind(panel));
  }
  if (pagesOpen) {
    visiblePanels.add("values");
    visiblePanels.add("state");
  }
  if (
    valuesPicker !== null ||
    valueStyle !== null ||
    pendingNewPanel === "values"
  ) {
    visiblePanels.add("values");
  }
  if (
    statePicker !== null ||
    stateRule !== null ||
    pendingNewPanel === "state"
  ) {
    visiblePanels.add("state");
  }
  visiblePanelsRef.current = [...visiblePanels].sort().join(",");

  useEffect(() => {
    let alive = true;
    let inFlight = false;
    const tick = async () => {
      if (inFlight || document.hidden) return;
      inFlight = true;
      try {
        const { epoch, seq } = traceRef.current;
        const meta = stateMetaRef.current;
        const next = await fetchState(
          epoch,
          seq,
          signalRef.current.epoch,
          signalRef.current.since,
          meta.stateRev,
          meta.configRev,
          meta.workspaceRev,
          meta.referenceRev,
          visiblePanelsRef.current,
          clientIdRef.current,
        );
        if (!alive) return;
        if (next === null) {
          setOnline(true);
          setError("");
          return;
        }
        const {
          traceEpoch,
          traceSeq,
          traceSeed,
          traceDelta,
          signalsEpoch,
          signalsMaxT,
          signalsSeed,
          signalsDelta,
          ...statePatch
        } = next;
        if (traceEpoch === 0) {
          // No mounted Trace panel: the server stops streaming frames and
          // the tab drops its buffer until the panel is opened again.
          if (traceRef.current.rows.length > 0) setTraceRows([]);
          traceRef.current = { epoch: null, seq: 0, rows: [] };
        } else {
          let rows = traceRef.current.rows;
          if (traceSeed) {
            rows = traceSeed;
            setTraceRows(rows);
            setTraceEpoch(traceEpoch);
          } else if (traceDelta?.length) {
            rows = [...traceDelta, ...rows].slice(0, TRACE_CAP);
            setTraceRows(rows);
          }
          traceRef.current = {
            epoch: traceEpoch,
            seq: traceSeq,
            rows,
          };
        }

        let series = signalRef.current.series;
        if (signalsSeed) {
          series = signalsSeed;
          setSignals(series);
          if (!adoptedInitialSeries.current) {
            adoptedInitialSeries.current = true;
            setGraphicSeries((old) =>
              Object.keys(old).length > 0
                ? old
                : {
                    [firstGraphicId]: {
                      chart: series
                        .filter((signal) => !signal.read)
                        .map((signal) => signal.key),
                      read: series
                        .filter((signal) => signal.read)
                        .map((signal) => signal.key),
                    },
                  },
            );
          }
        } else if (signalsDelta?.length) {
          const cap = signalDisplayCap(series.length);
          const byKey = new Map(series.map((entry) => [entry.key, entry]));
          for (const delta of signalsDelta) {
            const previous = byKey.get(delta.key);
            const points = appendSignalPoints(
              previous?.points,
              delta.points,
              cap,
            );
            byKey.set(delta.key, { ...delta, points });
          }
          series = [...byKey.values()];
          setSignals(series);
        }
        signalRef.current = {
          epoch: signalsEpoch,
          since: signalsMaxT,
          series,
        };

        if (meta.stateRev !== next.stateRev) {
          // Tail-only fields (traceSeed/signalsDelta etc.) are applied to
          // their own stores above; never retain them on the UI State.
          setState(
            (previous) => ({ ...(previous ?? {}), ...statePatch } as State),
          );
        }
        meta.stateRev = next.stateRev;
        if (next.configRev !== undefined) meta.configRev = next.configRev;
        if (next.workspaceRev !== undefined) meta.workspaceRev = next.workspaceRev;
        if (next.referenceRev !== undefined) meta.referenceRev = next.referenceRev;
        setOnline(true);
        setError("");
      } catch (e) {
        if (!alive) return;
        setOnline(false);
        setError(describeError(e));
      } finally {
        inFlight = false;
      }
    };
    void tick();
    const onVisibility = () => {
      if (!document.hidden) void tick();
    };
    document.addEventListener("visibilitychange", onVisibility);
    const timer = window.setInterval(tick, 100);
    return () => {
      alive = false;
      document.removeEventListener("visibilitychange", onVisibility);
      window.clearInterval(timer);
    };
  }, []);

  useEffect(() => {
    if (!sessionOpen) return;
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !fileBrowserOpen()) setSessionOpen(false);
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [sessionOpen]);

  useEffect(() => {
    if (!busesOpen) return;
    let alive = true;
    setHardwareLoading(true);
    fetchHardware()
      .then((data) => {
        if (!alive) return;
        setHardware(data);
        setHardwareError("");
      })
      .catch((error) => {
        if (alive) setHardwareError(String(error));
      })
      .finally(() => {
        if (alive) setHardwareLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [busesOpen, state?.hwRefresh]);

  useEffect(() => {
    if (!dockDrag) return;
    const move = (event: PointerEvent) => {
      const dockRect = workspaceRef.current?.getBoundingClientRect();
      if (!dockRect) return;
      if (dockDrag === "x") {
        const next = (event.clientX - dockRect.left) / dockRect.width;
        setDock((old) => setRatio(old, old.layout, "x", next));
        return;
      }
      const yRect =
        dock.layout === "main-side"
          ? sideRef.current?.getBoundingClientRect()
          : dockRect;
      if (!yRect) return;
      const next = (event.clientY - yRect.top) / yRect.height;
      setDock((old) => setRatio(old, old.layout, "y", next));
    };
    const up = () => {
      document.body.classList.remove("col-resizing", "row-resizing");
      setDockDrag(null);
    };
    document.body.classList.add(
      dockDrag === "x" ? "col-resizing" : "row-resizing",
    );
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    return () => {
      document.body.classList.remove("col-resizing", "row-resizing");
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
  }, [dockDrag, dock.layout]);

  const run = async (command: Command): Promise<boolean> => {
    setBusy(true);
    try {
      await sendCommand(command);
      setError("");
      return true;
    } catch (e) {
      reportFailure(describeError(e), true);
      return false;
    } finally {
      setBusy(false);
    }
  };

  // A browser preference, not project state: apply it once the core is
  // reachable, then let the Setup panel own later changes.
  useEffect(() => {
    if (historyBudgetSynced.current || !online || !state) return;
    historyBudgetSynced.current = true;
    const saved = Number(localStorage.getItem(HISTORY_BUDGET_KEY));
    if (
      Number.isFinite(saved) &&
      saved > 0 &&
      saved !== state.historyBudgetBytes
    ) {
      void run({ type: "set_history_budget", bytes: saved });
    }
  }, [online, state, run]);

  const addChartCursor = (t: number) => {
    const id = chartCursorSeq.current++;
    setChartCursors((old) => [...old, { id, t }]);
    return id;
  };

  const moveChartCursor = (id: number, t: number) => {
    setChartCursors((old) =>
      old.map((cursor) => (cursor.id === id ? { ...cursor, t } : cursor)),
    );
  };

  const removeChartCursor = (id: number) => {
    setChartCursors((old) => old.filter((cursor) => cursor.id !== id));
  };

  const clearChartCursors = () => setChartCursors([]);

  const graphicViewFor = (window: number): SignalView =>
    window === firstGraphicId
      ? signalView
      : (graphicViews[window] ?? signalView);

  const updateGraphicView = (
    window: number,
    update: SignalView | ((old: SignalView) => SignalView),
  ) => {
    if (window === firstGraphicId) {
      setSignalView(update);
      return;
    }
    setGraphicViews((old) => {
      const current = old[window] ?? signalView;
      const next = typeof update === "function" ? update(current) : update;
      return { ...old, [window]: next };
    });
  };

  const graphicCursorsFor = (window: number): ChartCursor[] =>
    window === firstGraphicId ? chartCursors : (graphicCursors[window] ?? []);

  const addGraphicCursor = (window: number, t: number) => {
    if (window === firstGraphicId) return addChartCursor(t);
    const id = chartCursorSeq.current++;
    setGraphicCursors((old) => ({
      ...old,
      [window]: [...(old[window] ?? []), { id, t }],
    }));
    return id;
  };

  const moveGraphicCursor = (window: number, id: number, t: number) => {
    if (window === firstGraphicId) {
      moveChartCursor(id, t);
      return;
    }
    setGraphicCursors((old) => ({
      ...old,
      [window]: (old[window] ?? []).map((cursor) =>
        cursor.id === id ? { ...cursor, t } : cursor,
      ),
    }));
  };

  const clearGraphicCursors = (window: number) => {
    if (window === firstGraphicId) {
      clearChartCursors();
      return;
    }
    setGraphicCursors((old) => ({ ...old, [window]: [] }));
  };

  const removeGraphicCursor = (window: number, id: number) => {
    if (window === firstGraphicId) {
      removeChartCursor(id);
      return;
    }
    setGraphicCursors((old) => ({
      ...old,
      [window]: (old[window] ?? []).filter((cursor) => cursor.id !== id),
    }));
  };

  const saveDerived = (defs: DerivedDef[]) => {
    // Pin the editor's resolution; the core never guesses between same-named
    // signals on different buses.
    const pinned = defs.map((definition) => ({
      ...definition,
      sources: resolveDerivedSources(definition.expression, derivedReferences),
    }));
    void run({ type: "set_derived", defs: pinned });
  };

  const removeDerived = (key?: string) => {
    if (!key) return;
    const id = key.startsWith("derived:") ? key.slice("derived:".length) : key;
    saveDerived(derivedDefs.filter((definition) => definition.id !== id));
  };

  const stateRowRule = (window: number, row: StateRow) => {
    if (row.kind === "derived") {
      const def = derivedDefs.find((definition) => definition.id === row.frame);
      if (def) setDerivedRule(def);
      return;
    }
    setStateRule({ window, row });
  };

  const stateRowRemove = (window: number, row: StateRow) => {
    if (row.kind === "derived") {
      removeDerived(row.frame);
      return;
    }
    void run({
      type: "remove_state",
      window,
      kind: row.kind,
      ch: row.ch,
      id: row.id,
      ext: row.ext,
      frame: row.frame,
      name: row.name,
    });
  };

  const chartSignalAction = (
    window: number,
    key: string,
    action: ChartSignalAction,
  ) => {
    if (action === "remove") {
      setSeriesKey(window, key, null);
    }
    if (key.startsWith("derived:")) {
      if (action === "remove") {
        removeDerived(key);
      } else {
        void run({ type: "chart_signal", key, action });
        announceHidden(action);
      }
      return;
    }
    void run({ type: "chart_signal", key, action });
    if (action !== "remove") {
      announceHidden(action);
    }
  };

  const copyChartSelection = async (target: "values" | "state") => {
    setPickerOpen(false);
    const keys = chartKeysFor(pickerGraphicWindow);
    if (keys.length === 0) {
      reportFailure("No plotted signals to copy");
      return;
    }
    setBusy(true);
    try {
      await Promise.all(
        keys.map((key) =>
          sendCommand({ type: "chart_signal", key, action: target }),
        ),
      );
      setError("");
      announceHidden(target);
      showToast(
        `Copied ${keys.length} signal(s) to ${target === "values" ? "Values" : "State"}`,
      );
    } catch (e) {
      reportFailure(describeError(e), true);
    } finally {
      setBusy(false);
    }
  };

  const catalogMessageFor = (
    frame: Frame,
    source: Catalog | null = catalog,
  ): CatalogMessage | null => {
    const channel = source?.channels.find(
      (entry) => entry.kind === frame.kind && entry.index === frame.bus,
    );
    return (
      channel?.messages.find(
        (message) =>
          message.id === frame.id && message.extended === frame.extended,
      ) ?? null
    );
  };

  const signalCommand = (
    frame: Frame,
    message: CatalogMessage,
    name: string,
    target: "chart" | "values" | "state",
    window = 0,
  ): Command => {
    if (target === "values" || target === "state") {
      return {
        type: target === "values" ? "add_value" : "add_state",
        window,
        kind: frame.kind,
        ch: frame.bus,
        id: frame.id,
        ext: frame.extended,
        frame: message.frame,
        name,
      };
    }
    if (frame.kind === "fr") {
      return {
        type: "select_fr_signal",
        bus: frame.bus,
        slot: frame.id,
        name,
      };
    }
    if (frame.kind === "eth") {
      return {
        type: "select_eth_signal",
        bus: frame.bus,
        frame: message.frame ?? frame.name,
        name,
      };
    }
    return {
      type: "select_signal",
      ch: frame.bus,
      id: frame.id,
      ext: frame.extended,
      name,
    };
  };

  /// The Trace right-click path: decode the whole message instead of making
  /// the user reopen the catalog and hunt for each signal.
  const addFrameSignalsTo = async (
    frame: Frame,
    target: "chart" | "values" | "state",
    onlyName?: string,
  ) => {
    setBusy(true);
    try {
      // The Trace menu can be the first thing a session touches; the picker
      // is not the only entry point for the catalog any more.
      let source = catalog;
      if (!source) {
        source = await fetchCatalog();
        setCatalog(source);
        setCatalogError("");
      }
      const message = catalogMessageFor(frame, source);
      if (!message || message.signals.length === 0) {
        reportFailure("No decoded signals in this frame");
        return;
      }
      const selected = onlyName
        ? message.signals.filter((signal) => signal.name === onlyName)
        : message.signals;
      if (selected.length === 0) {
        reportFailure(`No catalog signal named "${onlyName}"`);
        return;
      }
      const graphicWindow = activeGraphicWindow();
      const existing = new Set(
        target === "chart"
          ? chartKeysFor(graphicWindow)
          : target === "state"
            ? stateRowsFor(activeStateId).map((row) => row.key)
            : valueRowsFor(activeValuesId).map((row) => row.key),
      );
      const pending = selected.filter((signal) => !existing.has(signal.key));
      if (pending.length === 0) {
        const place =
          target === "chart" ? "on the chart" : `in ${target === "state" ? "State" : "Values"}`;
        reportFailure(
          onlyName
            ? `Signal "${onlyName}" is already ${place}`
            : `This message is already ${place}`,
        );
        return;
      }
      await Promise.all(
        pending.map((signal) =>
          sendCommand(
            signalCommand(
              frame,
              message,
              signal.name,
              target,
              target === "values"
                ? activeValuesId
                : target === "state"
                  ? activeStateId
                  : 0,
            ),
          ),
        ),
      );
      setError("");
      if (target === "chart") {
        setSeriesKeys(
          graphicWindow,
          pending.map((signal) => signal.key),
          "chart",
        );
      }
      announceHidden(
        target === "chart" ? "signals" : target === "state" ? "state" : "values",
      );
      showToast(
        `${pending.length} signal(s) added to ${
          target === "chart"
            ? "the chart"
            : target === "state"
              ? "State"
              : "Values"
        }`,
      );
    } catch (e) {
      reportFailure(describeError(e), true);
    } finally {
      setBusy(false);
    }
  };

  const addFrameSignals = (
    frame: Frame,
    target: "chart" | "values" | "state",
  ) => addFrameSignalsTo(frame, target);

  const addFrameSignal = (
    frame: Frame,
    name: string,
    target: "chart" | "values" | "state",
  ) => addFrameSignalsTo(frame, target, name);

  const viewTimeUs = (tUs: number): number => {
    const latest = traceRows[0]?.tUs ?? 0;
    const target = latest > 0 ? Math.min(tUs, latest) : tUs;
    traceJumpSeq.current += 1;
    setTraceJump({ tUs: target, nonce: traceJumpSeq.current });
    setSignalView((old) => ({ ...old, endS: target / 1e6 + old.windowS / 2 }));
    return target;
  };

  const goToTimeUs = (tUs: number, explainBehind = true) => {
    setTimeJumpOpen(false);
    const seconds = tUs / 1e6;
    const replaying =
      state?.runMode === "Replay" &&
      Boolean(state.log) &&
      state.measuring &&
      state.replayPosUs != null;
    // Replay is forward-only. A target ahead of the playhead becomes a play
    // target instead of a view jump, so the chart keeps following real data.
    if (replaying && state?.replayPosUs != null && tUs > state.replayPosUs) {
      void run({ type: "replay_play_to", target_us: tUs });
      showToast(`Replaying to ${seconds.toFixed(3)} s`);
      return;
    }
    const latest = traceRows[0]?.tUs ?? 0;
    if (latest > 0 && tUs > latest) {
      showToast(`Newest frame is at ${(latest / 1e6).toFixed(3)} s`);
    }
    const target = viewTimeUs(tUs);
    if (replaying && explainBehind) {
      showToast(`Replay only moves forward · view at ${(target / 1e6).toFixed(3)} s`);
    }
  };

  // Trigger jumps walk the *view*, not the playhead: after jumping to a
  // fired edge the next pair is relative to where the user is looking.
  const markerReferenceUs =
    signalView.endS !== null
      ? Math.round((signalView.endS - signalView.windowS / 2) * 1e6)
      : (state?.replayPosUs ?? traceRows[0]?.tUs ?? 0);

  const prevTriggerUs = useMemo(() => {
    let best: number | null = null;
    for (const fire of state?.triggerFires ?? []) {
      if (fire.atUs < markerReferenceUs - 1) best = fire.atUs;
    }
    return best;
  }, [markerReferenceUs, state?.triggerFires]);

  const nextTriggerUs = useMemo(() => {
    for (const fire of state?.triggerFires ?? []) {
      if (fire.atUs > markerReferenceUs + 1) return fire.atUs;
    }
    return null;
  }, [markerReferenceUs, state?.triggerFires]);

  const resetLayout = () => {
    setShellMode("standard");
    setDock(defaultDock());
    setFocusedSlot(0);
    setMaximizedSlot(null);
    setTraceColumns(DEFAULT_TRACE_COLUMNS);
    setSignalView({ windowS: 30, endS: null });
    showToast("Layout reset");
  };

  const applyDockLayout = (layout: LayoutId) => {
    setShellMode("standard");
    setDock((old) => setLayout(old, layout));
    setFocusedSlot(0);
    setMaximizedSlot(null);
    showToast("Layout: " + layoutInfo(layout).label);
  };

  const revealPanel = (panel: string, preferredSlot = focusedSlot) => {
    setShellMode("standard");
    const slot = Math.max(
      0,
      Math.min(preferredSlot, panelsFor(dock).length - 1),
    );
    const result = showPanel(dock, panel, slot);
    setDock(result.dock);
    setFocusedSlot(result.slot);
  };

  const announceHidden = (panel: PanelId) => {
    if (!panelsFor(dock).some((ref) => panelRefKind(ref) === panel)) {
      showToast(
        `${panelLabel(panel)} is not on screen; use a page header menu to show it`,
      );
    }
  };

  const setChartCursorAt = (slot: "A" | "B", tUs: number) => {
    const t = tUs / 1e6;
    const id = chartCursorSeq.current++;
    setChartCursors((old) => {
      const existing = old.find((cursor) => cursor.label === slot);
      if (existing) {
        return old.map((cursor) =>
          cursor.id === existing.id ? { ...cursor, t } : cursor,
        );
      }
      const labels = cursorLabels(old);
      const index = labels.indexOf(slot);
      if (index >= 0 && !old[index].label) {
        return old.map((cursor, i) =>
          i === index ? { ...cursor, t, label: slot } : cursor,
        );
      }
      return [...old, { id, t, label: slot }];
    });
    setSignalView((old) => ({ ...old, endS: t + old.windowS / 2 }));
    announceHidden("signals");
  };

  const placeChartCursor = (tUs: number) => {
    const t = tUs / 1e6;
    if (!chartCursors.some((cursor) => Math.abs(cursor.t - t) < 1e-6)) {
      addChartCursor(t);
    }
    setSignalView((old) => ({ ...old, endS: t + old.windowS / 2 }));
    announceHidden("signals");
  };

  const resetChartTools = () => {
    setChartCursors([]);
    setSignalView({ windowS: 30, endS: null });
    setReference(null);
  };

  const proceedPending = (pending: PendingUnsavedAction) => {
    void Promise.resolve()
      .then(() => pending.proceed())
      .catch((error) => {
        reportFailure(describeError(error));
      });
  };

  const confirmUnsaved = (
    title: string,
    message: string,
    proceed: () => unknown,
    labels?: Pick<PendingUnsavedAction, "saveLabel" | "discardLabel">,
  ) => {
    const action: PendingUnsavedAction = { title, message, proceed, ...labels };
    if (!dirty) {
      proceedPending(action);
      return;
    }
    setUnsavedError("");
    setPendingUnsaved(action);
  };

  const openProjectPath = async (path: string) => {
    resetChartTools();
    const opened = await run({ type: "open_project", path });
    setSessionOpen(false);
    setScriptsOpen(false);
    return opened;
  };

  const loadProject = (path: string) => {
    const value = path.trim();
    if (!value) return;
    confirmUnsaved(
      "Open project",
      `Open “${baseName(value)}”? Unsaved changes to the current project will be lost.`,
      () => openProjectPath(value),
    );
  };

  const loadLog = async (path: string, play = true): Promise<boolean> => {
    const value = path.trim();
    if (!value) return false;
    const opened = await run({ type: "open_log", path: value, play });
    resetChartTools();
    return opened;
  };

  // Explicit open actions (R menu, empty workspace, Run mode menu, drag-drop)
  // all start playback; picking the active source inside Replay setup only
  // swaps the parked source until Start.
  const openLogPath = async (path: string) => {
    if (await loadLog(path, true)) showToast(`Opened ${baseName(path)}`);
  };

  const openRecordingPicker = async () => {
    try {
      const path = await pickHost({
        mode: "file",
        title: "Open recording",
        accept: ["asc", "blf", "pcap", "pcapng"],
        initialPath: projectFolder,
      });
      if (path) await openLogPath(path);
    } catch (error) {
      reportFailure(describeError(error), true);
    }
  };

  const pushWorkspace = () =>
    sendCommand({
      type: "set_web_workspace",
      rev: state?.workspaceRev ?? 0,
      workspace: workspaceView,
    });

  const projectPanels = () =>
    panelBook.pages.map((page) => JSON.parse(exportPanelFile(page)) as unknown);

  const writeProject = async (path: string | null) => {
    // Flush the current view before the file is written; the debounced sync
    // may still be waiting and would otherwise save the previous workspace.
    await pushWorkspace().catch(() => {});
    const saved = await run({
      type: "save_project",
      path,
      panels: projectPanels(),
    });
    if (saved) setPanelDirty(false);
    return saved;
  };

  const saveProject = (path: string | null) => writeProject(path);

  const saveProjectAs = async (): Promise<boolean> => {
    const base = (state?.project || "roxy-can").replace(/\.rxproj$/i, "");
    const path = await pickHost({
      mode: "save",
      title: "Save roxy-can project",
      accept: ["rxproj"],
      initialPath: projectFolder,
      initialName: `${base}.rxproj`,
    });
    return path ? writeProject(path) : false;
  };

  // Shortcuts are registered once per dependency change; this keeps Ctrl+S on
  // the current Panel book instead of the render that installed the listener.
  const saveProjectRef = useRef(saveProject);
  saveProjectRef.current = saveProject;
  const saveProjectAsRef = useRef(saveProjectAs);
  saveProjectAsRef.current = saveProjectAs;

  const saveUnsavedAndContinue = async () => {
    if (!pendingUnsaved || unsavedBusy) return;
    setUnsavedBusy(true);
    setUnsavedError("");
    try {
      const saved = state?.projectPath
        ? await saveProject(null)
        : await saveProjectAs();
      if (!saved) {
        setUnsavedError("The project was not saved, so the action was cancelled.");
        return;
      }
      const pending = pendingUnsaved;
      setPendingUnsaved(null);
      proceedPending(pending);
    } finally {
      setUnsavedBusy(false);
    }
  };

  const discardUnsavedAndContinue = () => {
    if (!pendingUnsaved || unsavedBusy) return;
    const pending = pendingUnsaved;
    setPendingUnsaved(null);
    setUnsavedError("");
    proceedPending(pending);
  };

  const cancelUnsaved = () => {
    if (unsavedBusy) return;
    setPendingUnsaved(null);
    setUnsavedError("");
  };

  const rememberDroppedDescription = async (file: File) => {
    const lower = file.name.toLowerCase();
    if (!/\.(dbc|arxml|xml|fibex)$/.test(lower)) {
      throw new Error("Drop a DBC, ARXML or FIBEX description here");
    }
    const path = await uploadFile(file);
    setPendingDescription({
      name: file.name,
      path,
      kind: lower.endsWith(".dbc")
        ? "dbc"
        : lower.endsWith(".arxml")
          ? "arxml"
          : "fibex",
    });
  };

  const uploadAndOpenProject = async (file: File) => {
    try {
      const path = await uploadFile(file);
      if (await openProjectPath(path)) showToast(`Opened ${file.name}`);
    } catch (error) {
      reportFailure(`Could not open ${file.name}: ${describeError(error)}`);
    }
  };

  const handleDroppedFile = async (file: File) => {
    const name = file.name.toLowerCase();
    try {
      if (name.endsWith(".rxproj")) {
        confirmUnsaved(
          "Open project",
          `Open “${file.name}”? Unsaved changes to the current project will be lost.`,
          () => uploadAndOpenProject(file),
        );
        return;
      }
      if (/\.(asc|blf|pcap|pcapng)$/.test(name)) {
        const path = await uploadFile(file);
        if (await run({ type: "open_log", path, play: true })) {
          resetChartTools();
          showToast(`Opened ${file.name}`);
        }
        return;
      }
      if (name.endsWith(".rxpanel")) {
        let raw: unknown;
        try {
          raw = JSON.parse(await file.text());
        } catch {
          reportFailure("That Panel file is not valid JSON");
          return;
        }
        const result = importPanelFile(raw);
        if ("error" in result) {
          reportFailure(result.error);
          return;
        }
        dismissFailure();
        const added = addPanelPageFromFile(panelBook, result.page);
        updatePanelBook(added.book);
        setShellMode("panel");
        showToast(`Imported ${added.page.name}`);
        return;
      }
      if (/\.(dbc|arxml|xml|fibex)$/.test(name)) {
        await rememberDroppedDescription(file);
        openBuses();
        return;
      }
      reportFailure(
        `Unsupported file “${file.name}”. Drop a .rxproj, a recording, a .rxpanel page, or a DBC/ARXML/FIBEX description.`,
      );
    } catch (error) {
      reportFailure(`Drop failed: ${describeError(error)}`);
    }
  };

  const handleDrop = (event: DragEvent) => {
    const file = event.dataTransfer?.files?.[0];
    if (!file) return;
    event.preventDefault();
    void handleDroppedFile(file);
  };

  const openProjectPicker = () => {
    confirmUnsaved(
      "Open project",
      "Open another project? Unsaved changes to the current project will be lost.",
      async () => {
        const path = await pickHost({
          mode: "file",
          title: "Open roxy-can project",
          accept: ["rxproj"],
          initialPath: projectFolder,
        });
        if (path) await openProjectPath(path);
      },
    );
  };

  const createSampleProject = () => {
    confirmUnsaved(
      "Create sample project",
      "Creating a sample project replaces the current project. Unsaved changes will be lost.",
      async () => {
        const folder = await pickHost({
          mode: "folder",
          title: "Choose a folder for the sample project",
          initialPath: projectFolder,
        });
        if (folder) {
          await run({ type: "create_sample_project", parent: folder });
        }
      },
    );
  };

  const addReplayFile = async () => {
    const path = await pickHost({
      mode: "file",
      title: "Add replay recording",
      accept: ["asc", "blf", "pcap", "pcapng"],
      initialPath: projectFolder,
    });
    if (path) void run({ type: "add_replay_file", path });
  };

  const addReplayFolder = async () => {
    const folder = await pickHost({
      mode: "folder",
      title: "Add replay folder",
      initialPath: projectFolder,
    });
    if (folder) void run({ type: "add_replay_folder", path: folder });
  };

  const catalogBusKey = (state?.buses ?? [])
    .map(
      (bus) =>
        `${bus.index}:${bus.kind}:${bus.descriptions
          .map((description) => description.path)
          .join(",")}`,
    )
    .join("|");
  catalogKeyRef.current = catalogBusKey;

  const loadCatalog = async () => {
    setCatalogLoading(true);
    try {
      const next = await fetchCatalog();
      setCatalog(next);
      setCatalogKey(catalogKeyRef.current);
      setCatalogError("");
    } catch (e) {
      setCatalogError(describeError(e));
    } finally {
      setCatalogLoading(false);
    }
  };

  // The script editor's `Message.Signal` completion needs the DBC tree even
  // when the signal picker was never opened.
  useEffect(() => {
    if (scriptsOpen && !catalog && !catalogLoading) void loadCatalog();
  }, [scriptsOpen, catalog, catalogLoading]);

  // Computed expressions reference the whole catalog, not just plotted lanes.
  useEffect(() => {
    if (sysvarsOpen && !catalog && !catalogLoading) {
      void loadCatalog();
    }
  }, [sysvarsOpen, catalog, catalogLoading]);

  // Panel setpoints pick from the catalog's writable signals. The catalog is
  // also invalidated when buses/descriptions change: a Panel opened before
  // the DBC finished loading must not keep an empty message list.
  useEffect(() => {
    if (shellMode !== "panel" || catalogLoading) return;
    if (!catalog || catalogKey !== catalogBusKey) void loadCatalog();
  }, [shellMode, catalog, catalogLoading, catalogKey, catalogBusKey]);

  // Closing the tab with unsaved project changes would discard them silently;
  // the browser's own prompt is the only warning that works on unload.
  useEffect(() => {
    if (!state?.dirty && !panelDirty) return;
    const warn = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [state?.dirty, panelDirty]);

  // The browser tab is a second place the user looks for "which project is
  // this?", so follow the project name (or the replayed log when untitled).
  useEffect(() => {
    const label = state?.project || (state?.log ? baseName(state.log) : "");
    const mark = state?.dirty || panelDirty ? " *" : "";
    document.title = label
      ? `${label}${mark} · Roxy CAN`
      : `Roxy CAN${mark}`;
  }, [state?.project, state?.log, state?.dirty, panelDirty]);

  const openPicker = (window?: number) => {
    const target = window ?? activeGraphicWindow();
    setPickerGraphicWindow(target);
    revealPanel(panelRef("signals", target));
    setSessionOpen(false);
    setScriptsOpen(false);
    setBusesOpen(false);
    setGeneratorOpen(false);
    setTriggersOpen(false);
    setSysvarsOpen(false);
    setValuesPicker(null);
    setStatePicker(null);
    setPickerOpen(true);
    void loadCatalog();
  };

  const openGenerator = () => {
    setSessionOpen(false);
    setScriptsOpen(false);
    setBusesOpen(false);
    setPickerOpen(false);
    setValuesPicker(null);
    setStatePicker(null);
    setTriggersOpen(false);
    setSysvarsOpen(false);
    setGeneratorOpen(true);
    void loadCatalog();
  };

  const openTriggers = () => {
    setSessionOpen(false);
    setScriptsOpen(false);
    setBusesOpen(false);
    setPickerOpen(false);
    setValuesPicker(null);
    setStatePicker(null);
    setGeneratorOpen(false);
    setSysvarsOpen(false);
    setTriggersOpen(true);
    void loadCatalog();
  };

  const openVariables = (tab: "values" | "computed" = "values") => {
    setSessionOpen(false);
    setScriptsOpen(false);
    setBusesOpen(false);
    setPickerOpen(false);
    setValuesPicker(null);
    setStatePicker(null);
    setGeneratorOpen(false);
    setTriggersOpen(false);
    setVariablesTab(tab);
    setSysvarsOpen(true);
  };

  const openValuesPicker = (window?: number) => {
    setSessionOpen(false);
    setScriptsOpen(false);
    setBusesOpen(false);
    setPickerOpen(false);
    setStatePicker(null);
    setGeneratorOpen(false);
    setTriggersOpen(false);
    setSysvarsOpen(false);
    setValuesPicker(window && window > 0 ? window : 0);
    void loadCatalog();
  };

  const onNewPanel = (
    kind: "values" | "state" | "trace" | "messages" | "signals",
  ) => {
    if (kind === "signals") {
      const id = Math.max(0, ...graphicInstances.map((entry) => entry.id)) + 1;
      setGraphicInstances((old) => [...old, { id, name: `Graphic ${id}` }]);
      setGraphicViews((old) => ({ ...old, [id]: { ...signalView } }));
      setGraphicCursors((old) => ({ ...old, [id]: [] }));
      setGraphicSeries((old) => ({
        ...old,
        [id]: { chart: chartKeysFor(pickerGraphicWindow), read: [] },
      }));
      setExtraSignalViews((old) => ({
        ...old,
        [id]: { ...signalViewFor(firstGraphicId) },
      }));
      setExtraGraphicYModes((old) => ({
        ...old,
        [id]: { ...yModesFor(firstGraphicId) },
      }));
      setExtraReferences((old) => ({ ...old, [id]: null }));
      revealPanel(panelRef("signals", id));
      return;
    }
    if (kind === "trace") {
      const id = Math.max(0, ...traceInstances.map((entry) => entry.id)) + 1;
      setTraceInstances((old) => [...old, { id, name: `Trace ${id}` }]);
      setExtraTraceViews((old) => ({
        ...old,
        [id]: { ...traceViewFor(firstTraceId) },
      }));
      revealPanel(panelRef("trace", id));
      return;
    }
    if (kind === "messages") {
      const id = Math.max(0, ...messageInstances.map((entry) => entry.id)) + 1;
      setMessageInstances((old) => [...old, { id, name: `Messages ${id}` }]);
      setExtraMessageViews((old) => ({
        ...old,
        [id]: { ...messageViewFor(firstMessageId) },
      }));
      revealPanel(panelRef("messages", id));
      return;
    }
    setPendingNewPanel(kind);
    void run({
      type: kind === "values" ? "add_values_window" : "add_state_window",
    });
  };

  const assignedRecorders = (filterId: string) =>
    Object.entries(recorderFilters)
      .filter(([, assigned]) => assigned === filterId)
      .map(([id]) => Number(id));

  const windowFilterKey = (kind: FilterableKind, id: number) =>
    `${kind}:${id}`;
  const filterForWindow = (kind: FilterableKind, id: number) => {
    const filterId = windowFilters[windowFilterKey(kind, id)];
    return filterId
      ? measurementFilters.find((filter) => filter.id === filterId)
      : undefined;
  };
  const windowConnected = (kind: FilterableKind, id: number) => {
    if (windowEnabled[windowFilterKey(kind, id)] === false) return false;
    return filterForWindow(kind, id)?.enabled !== false;
  };
  const assignWindowFilter = (
    kind: FilterableKind,
    id: number,
    filterId: string | null,
  ) => {
    setWindowFilters((old) => {
      const next = { ...old };
      const key = windowFilterKey(kind, id);
      if (filterId) next[key] = filterId;
      else delete next[key];
      return next;
    });
  };
  const setWindowConnected = (
    kind: FilterableKind,
    id: number,
    enabled: boolean,
  ) => {
    setWindowEnabled((old) => ({
      ...old,
      [windowFilterKey(kind, id)]: enabled,
    }));
  };


  const addMeasurementFilter = () => {
    const id = `mf-${Date.now().toString(36)}`;
    setMeasurementFilters((old) => [
      ...old,
      { id, name: `Filter ${old.length + 1}`, text: "", enabled: true },
    ]);
  };

  const updateMeasurementFilter = (
    id: string,
    patch: Partial<MeasurementFilter>,
  ) => {
    setMeasurementFilters((old) =>
      old.map((filter) => (filter.id === id ? { ...filter, ...patch } : filter)),
    );
    const ids = assignedRecorders(id);
    if (patch.text !== undefined) {
      for (const recorder of ids) {
        void run({
          type: "set_recorder_filter",
          id: recorder,
          text: patch.text,
        });
      }
    }
    if (patch.enabled !== undefined) {
      for (const recorder of ids) {
        void run({
          type: "set_recorder_enabled",
          id: recorder,
          enabled: patch.enabled,
        });
      }
    }
  };

  const deleteMeasurementFilter = (id: string) => {
    setMeasurementFilters((old) => old.filter((filter) => filter.id !== id));
    setRecorderFilters((old) => {
      const next = { ...old };
      for (const [recorder, filter] of Object.entries(next)) {
        if (filter === id) delete next[recorder];
      }
      return next;
    });
    setWindowFilters((old) => {
      const next = { ...old };
      for (const [window, filter] of Object.entries(next)) {
        if (filter === id) delete next[window];
      }
      return next;
    });
  };

  const assignRecorderFilter = (recorder: number, filterId: string | null) => {
    setRecorderFilters((old) => {
      const next = { ...old };
      if (filterId) next[String(recorder)] = filterId;
      else delete next[String(recorder)];
      return next;
    });
    void run({
      type: "set_recorder_filter",
      id: recorder,
      text: filterId
        ? (measurementFilters.find((filter) => filter.id === filterId)?.text ??
          "")
        : "",
    });
    if (filterId) {
      const filter = measurementFilters.find((entry) => entry.id === filterId);
      if (filter) {
        void run({
          type: "set_recorder_enabled",
          id: recorder,
          enabled: filter.enabled,
        });
      }
    }
  };

  const setRecorderEnabled = (id: number, enabled: boolean) => {
    void run({ type: "set_recorder_enabled", id, enabled });
  };

  const openExport = (kind: string) => {
    setExportKind(kind);
    setExportOpen(true);
  };

  useEffect(() => {
    // The app owns the right-click surface. Custom menus already call
    // preventDefault; slots add their own chooser, and the remaining app
    // surface gets the measurement menu. Editable fields and the script editor
    // keep the native menu for cut and paste.
    const onContextMenu = (event: MouseEvent) => {
      if (event.defaultPrevented) return;
      const target = event.target;
      if (!(target instanceof Element)) return;
      if (
        target.closest(
          "input, textarea, select, [contenteditable='true'], .cm-editor, a[href]",
        )
      ) {
        return;
      }
      event.preventDefault();
      if (
        target.closest(
          ".modal-backdrop, .app-menu, .row-menu, .filter-popover",
        )
      ) {
        return;
      }
      setGlobalMenu({ x: event.clientX, y: event.clientY });
    };
    document.addEventListener("contextmenu", onContextMenu);
    return () => document.removeEventListener("contextmenu", onContextMenu);
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const target = event.target as HTMLElement | null;
      // App-wide shortcuts belong to the workspace. Dialogs, menus and their
      // editors own the keyboard while they are open: in particular F9 is a
      // breakpoint and Ctrl+S saves the .rxcan in the script editor.
      const overlayOpen = Boolean(
        document.querySelector(
          ".modal-backdrop, .app-menu, .row-menu, .filter-popover",
        ),
      );
      // Check both the event target and the focused element. A synthetic or
      // bubbled event must not turn a literal "?" in a name or script into
      // help while an editable surface still owns the caret.
      const active = document.activeElement;
      if (
        globalShortcutsBlocked(target, overlayOpen) ||
        (active instanceof HTMLElement &&
          active !== target &&
          globalShortcutsBlocked(active, false))
      ) {
        return;
      }
      const mod = event.ctrlKey || event.metaKey;
      const key = event.key.toLowerCase();
      if (event.altKey && event.shiftKey && key === "p") {
        event.preventDefault();
        setShellMode((old) => (old === "panel" ? "standard" : "panel"));
        setPanelEditing(false);
        setMaximizedSlot(null);
        return;
      }
      if (event.altKey && event.shiftKey && /^[12]$/.test(event.key)) {
        event.preventDefault();
        revealPanel(event.key === "1" ? "trace" : "messages");
        return;
      }
      if (
        shellMode !== "panel" &&
        event.altKey &&
        !mod &&
        /^[1-4]$/.test(event.key)
      ) {
        event.preventDefault();
        applyDockLayout(
          (["focus", "split", "main-side", "quad"] as LayoutId[])[
            Number(event.key) - 1
          ],
        );
        return;
      }
      if (event.key === "F9") {
        event.preventDefault();
        void run({ type: state?.measuring ? "stop" : "start" });
      } else if (event.key === "F10") {
        if (!state?.measuring) return;
        event.preventDefault();
        void run({ type: "pause", on: !state?.tracePaused });
      } else if (event.key === "F2") {
        event.preventDefault();
        // The focused page's filter wins; fall back to any visible panel so
        // F2 still works before the workspace has been clicked.
        const slot = document.querySelector(
          `.dock-slot[data-slot="${focusedSlot}"]`,
        );
        const input =
          slot?.querySelector<HTMLInputElement>(
            ".panel-head input[type='search'], .trace-panel input[type='search']",
          ) ??
          document.querySelector<HTMLInputElement>(
            ".trace-panel input[type='search'], .panel-head input[type='search']",
          );
        input?.focus();
      } else if (mod && event.shiftKey && key === "s") {
        event.preventDefault();
        void saveProjectAsRef.current();
      } else if (mod && key === "s") {
        event.preventDefault();
        if (state?.projectPath) void saveProjectRef.current(null);
        else void saveProjectAsRef.current();
      } else if (mod && key === "o") {
        event.preventDefault();
        void openProjectPicker();
      } else if (mod && key === "e") {
        event.preventDefault();
        if (shellMode !== "panel") {
          const visibleMain = panelsFor(dock).find(
            (panel) => panel === "trace" || panel === "messages",
          );
          openExport(visibleMain === "messages" ? "messages" : "trace");
        }
      } else if (mod && key === "k") {
        event.preventDefault();
        setPaletteOpen(true);
      } else if (mod && key === "g") {
        event.preventDefault();
        setTimeJumpOpen(true);
      } else if (mod && key === "q") {
        event.preventDefault();
        setConfirmExit(true);
      } else if (
        event.key === "?" ||
        (!mod && event.shiftKey && event.key === "/")
      ) {
        event.preventDefault();
        setHelpOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [
    state?.measuring,
    state?.projectPath,
    state?.tracePaused,
    shellMode,
    dock,
    focusedSlot,
  ]);

  const openStatePicker = (window?: number) => {
    setSessionOpen(false);
    setScriptsOpen(false);
    setBusesOpen(false);
    setPickerOpen(false);
    setValuesPicker(null);
    setGeneratorOpen(false);
    setTriggersOpen(false);
    setSysvarsOpen(false);
    setStatePicker(window && window > 0 ? window : 0);
    void loadCatalog();
  };

  const closeDialogs = () => {
    setSessionOpen(false);
    setScriptsOpen(false);
    setBusesOpen(false);
    setPendingDescription(null);
    setPickerOpen(false);
    setValuesPicker(null);
    setStatePicker(null);
    setGeneratorOpen(false);
    setTriggersOpen(false);
    setSysvarsOpen(false);
    setExportOpen(false);
    setHelpOpen(false);
    setPagesOpen(false);
    setStateRule(null);
    setValueStyle(null);
  };

  const requestExit = () => {
    if (dirty) {
      confirmUnsaved(
        "Exit roxy-can",
        "Unsaved project changes will not be saved. Stop the web server and exit?",
        () => {
          void run({ type: "shutdown" });
        },
        { saveLabel: "Save and exit", discardLabel: "Discard and exit" },
      );
      return;
    }
    setConfirmExit(true);
  };

  const openPages = (focus: PagesFocus | null = null) => {
    closeDialogs();
    setPagesFocus(focus);
    setPagesOpen(true);
  };

  const openBuses = () => {
    closeDialogs();
    setBusesOpen(true);
  };
  const openScripts = () => {
    closeDialogs();
    setScriptsOpen(true);
  };

  const openWindowFilter = (
    instanceKind: FilterableKind,
    instanceId: number,
  ) => {
    openPages({ kind: "window", instanceKind, instanceId });
  };

  const openReplay = () => {
    closeDialogs();
    setSessionOpen(true);
  };
  const openReplayChannels = () => {
    openReplay();
    // The dialog mounts a frame after the state change; bring the map into
    // view when a long recordings list would otherwise push it below the fold.
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        document
          .getElementById("replay-channel-map")
          ?.scrollIntoView({ block: "nearest" });
      });
    });
  };

  const openHelp = () => {
    closeDialogs();
    setHelpOpen(true);
  };

  const defineSysVar = (edit: SysVarEdit) => {
    void run({
      type: "define_sys_var",
      namespace: edit.namespace,
      name: edit.name,
      init: edit.init,
      min: edit.min,
      max: edit.max,
      unit: edit.unit,
      comment: edit.comment,
      band_set_id: edit.bandSetId ?? null,
      old_namespace: edit.oldNamespace,
      old_name: edit.oldName,
    });
  };

  /// The Graphic whose picker/actions are currently in focus. Global entries
  /// (command palette, Trace context menu) use the visible Graphic or the
  /// first instance.
  const activeGraphicWindow = () => {
    const slots = dock.panels[dock.layout];
    const focused = parsePanelRef(slots[focusedSlot]);
    if (focused?.kind === "signals") return focused.window || firstGraphicId;
    for (const slot of slots) {
      const ref = parsePanelRef(slot);
      if (ref?.kind === "signals") return ref.window || firstGraphicId;
    }
    return firstGraphicId;
  };

  const activeTraceWindow = () => {
    const slots = dock.panels[dock.layout];
    const focused = parsePanelRef(slots[focusedSlot]);
    if (focused?.kind === "trace") return focused.window || firstTraceId;
    for (const slot of slots) {
      const ref = parsePanelRef(slot);
      if (ref?.kind === "trace") return ref.window || firstTraceId;
    }
    return firstTraceId;
  };

  const showInTrace = (query: string, bus?: string) => {
    const window = activeTraceWindow();
    updateTraceView(window, {
      query,
      ...(bus !== undefined ? { bus } : {}),
    });
    revealPanel(panelRef("trace", window));
  };

  const showMessageInTrace = (message: Message) =>
    showInTrace(
      `id:${message.addr || `0x${message.id.toString(16).toUpperCase()}`}`,
      message.busName,
    );

  const allGraphicKeys = () => {
    const keys = new Set<string>();
    for (const selection of Object.values(graphicSeries)) {
      for (const key of selection.chart) keys.add(key);
      for (const key of selection.read) keys.add(key);
    }
    return keys;
  };

  /// Keeps the core's session subscription in step with the per-Graphic
  /// selection. The core owns samples; each Graphic owns which of them it
  /// plots. A key used by another instance stays subscribed.
  const ensureGraphicSubscription = (key: string, on: boolean) => {
    const pending = pendingGraphicSubscriptions.current;
    if (pending.has(key)) return;
    let command: Command | null = null;
    const hit = findCatalogSignal(catalog, key);
    if (hit) {
      command = catalogSignalCommand(
        hit.channel,
        hit.message,
        hit.signal,
        on ? false : null,
      );
    } else if (key.startsWith("derived:")) {
      const id = key.slice("derived:".length);
      const definition = derivedDefs.find((entry) => entry.id === id);
      if (definition) {
        command = on
          ? {
              type: "select_derived_signal",
              id: definition.id,
              name: definition.name,
              read: false,
            }
          : { type: "unselect_derived_signal", id: definition.id, name: definition.name };
      }
    }
    if (!command) return;
    pending.add(key);
    void sendCommand(command)
      .catch(() => {})
      .finally(() => pending.delete(key));
  };

  const setSeriesKeys = (
    window: number,
    keys: string[],
    mode: "chart" | "read" | null,
  ) => {
    if (keys.length === 0) return;
    const removing = new Set(keys);
    const before = allGraphicKeys();
    setGraphicSeries((old) => {
      const current = old[window] ?? { chart: [], read: [] };
      const chart = current.chart.filter((item) => !removing.has(item));
      const read = current.read.filter((item) => !removing.has(item));
      if (mode === "chart") {
        chart.push(...keys.filter((key) => !chart.includes(key)));
      } else if (mode === "read") {
        read.push(...keys.filter((key) => !read.includes(key)));
      }
      return { ...old, [window]: { chart, read } };
    });
    for (const key of keys) {
      if (mode !== null) {
        if (!before.has(key)) ensureGraphicSubscription(key, true);
        continue;
      }
      const otherUses = Object.entries(graphicSeries).some(
        ([id, selection]) =>
          Number(id) !== window &&
          (selection.chart.includes(key) || selection.read.includes(key)),
      );
      if (!otherUses) ensureGraphicSubscription(key, false);
    }
  };

  const setSeriesKey = (
    window: number,
    key: string,
    mode: "chart" | "read" | null,
  ) => setSeriesKeys(window, [key], mode);

  // Project files carry the selection; the core only keeps the union of
  // subscribed samples. Adopt any missing subscriptions when a project loads
  // so instances beyond the first can plot their own signals.
  useEffect(() => {
    if (!workspaceHydrated) return;
    const live = new Set(signals.map((signal) => signal.key));
    for (const key of allGraphicKeys()) {
      if (live.has(key)) continue;
      ensureGraphicSubscription(key, true);
    }
  }, [workspaceHydrated, signals, graphicSeries, catalog, derivedDefs]);

  const toggleSignal = (
    _channel: CatalogChannel,
    _message: CatalogMessage,
    signal: CatalogSignal,
    selected: boolean,
  ) => {
    setSeriesKey(pickerGraphicWindow, signal.key, selected ? "chart" : null);
    if (selected) {
      setReadSignals((old) => old.filter((spec) => spec.key !== signal.key));
    }
  };

  const toggleReadSignal = (
    channel: CatalogChannel,
    message: CatalogMessage,
    signal: CatalogSignal,
    on: boolean,
  ) => {
    setSeriesKey(pickerGraphicWindow, signal.key, on ? "read" : null);
    if (on) {
      const spec = catalogSignalSpec(channel, message, signal);
      setReadSignals((old) => [
        ...old.filter((candidate) => candidate.key !== spec.key),
        spec,
      ]);
      return;
    }
    setReadSignals((old) => old.filter((spec) => spec.key !== signal.key));
  };

  type ObserverTarget = "values" | "state";

  const observerSignalCommand = (
    channel: CatalogChannel,
    message: CatalogMessage,
    signal: CatalogSignal,
    target: ObserverTarget,
    on: boolean,
    window = 0,
  ): Command => ({
    type: (target === "values"
      ? on
        ? "add_value"
        : "remove_value"
      : on
        ? "add_state"
        : "remove_state") as "add_value" | "remove_value" | "add_state" | "remove_state",
    window,
    kind: channel.kind,
    ch: channel.index,
    id: message.id,
    ext: message.extended,
    frame: message.frame,
    name: signal.name,
  });

  /// Frame-level actions send the whole set together instead of racing one
  /// request per signal through run().
  const applySignalBatch = async (
    signals: CatalogSignal[],
    make: (signal: CatalogSignal) => Command,
  ): Promise<boolean> => {
    if (signals.length === 0) return true;
    setBusy(true);
    try {
      await Promise.all(signals.map((signal) => sendCommand(make(signal))));
      setError("");
      return true;
    } catch (e) {
      reportFailure(describeError(e), true);
      return false;
    } finally {
      setBusy(false);
    }
  };

  const toggleDerivedSignal = (definition: DerivedDef, on: boolean) => {
    setSeriesKey(
      pickerGraphicWindow,
      `derived:${definition.id}`,
      on ? "chart" : null,
    );
    if (!on) {
      setDerivedReads((old) =>
        old.filter((entry) => entry.id !== definition.id),
      );
    }
  };

  const toggleDerivedRead = (definition: DerivedDef, on: boolean) => {
    setSeriesKey(
      pickerGraphicWindow,
      `derived:${definition.id}`,
      on ? "read" : null,
    );
    setDerivedReads((old) =>
      on
        ? [
            ...old.filter((entry) => entry.id !== definition.id),
            { id: definition.id, name: definition.name },
          ]
        : old.filter((entry) => entry.id !== definition.id),
    );
  };

  const toggleDerivedObserver = (
    target: "values" | "state",
    definition: DerivedDef,
    on: boolean,
    window = 0,
  ) => {
    const common = {
      window,
      kind: "derived",
      ch: 0,
      id: 0,
      ext: false,
      frame: definition.id,
      name: definition.name,
    };
    if (target === "values") {
      void run(
        on
          ? { type: "add_value", ...common }
          : { type: "remove_value", ...common },
      );
    } else {
      void run(
        on
          ? { type: "add_state", ...common }
          : { type: "remove_state", ...common },
      );
    }
  };

  const moveSignal = (window: number, key: string, to: number) => {
    const keys = chartKeysFor(window);
    const from = keys.indexOf(key);
    const target = clamp(to, 0, keys.length - 1);
    if (from < 0 || from === target) return;
    const next = [...keys];
    const [moved] = next.splice(from, 1);
    next.splice(target, 0, moved);
    setGraphicSeries((old) => ({
      ...old,
      [window]: { ...(old[window] ?? { chart: [], read: [] }), chart: next },
    }));
    void run({ type: "move_signal", key, to: target });
  };

  const refreshHardware = () => void run({ type: "refresh_hardware" });
  const attachHardware = (bus: number, driver: string, index: number) =>
    void run({ type: "attach_hardware", bus, driver, index });
  const detachHardware = (bus: number) =>
    void run({ type: "detach_hardware", bus });
  const attachFrHardware = (bus: number, index: number) =>
    void run({ type: "attach_fr_hardware", bus, index });
  const detachFrHardware = (bus: number) =>
    void run({ type: "detach_fr_hardware", bus });
  const addBus = (kind: "can" | "flexray" | "ethernet") =>
    void run({ type: "add_bus", kind });
  const removeBus = (bus: number) => void run({ type: "remove_bus", ch: bus });
  const renameBus = (bus: number, name: string) =>
    void run({ type: "rename_bus", ch: bus, name });
  const setBusRates = (bus: number, arb: number, fd: number) =>
    void run({
      type: "set_bus_rates",
      ch: bus,
      bitrate_kbps: arb,
      fd_data_kbps: fd,
    });
  const scanArxml = (path: string) =>
    void run({ type: "scan_arxml", path });
  const addBusDescription = (
    bus: number,
    kind: string,
    path: string,
    cluster?: string,
  ) =>
    void run({
      type: "add_bus_description",
      bus,
      kind,
      path,
      cluster: cluster ?? "",
    });
  const removeBusDescription = (
    bus: number,
    kind: string,
    path: string,
    cluster?: string,
  ) =>
    void run({
      type: "remove_bus_description",
      bus,
      kind,
      path,
      cluster: cluster ?? "",
    });
  const setEntryActive = (entry: TxEntry, on: boolean) =>
    void run({ type: "set_entry_active", ch: entry.channel, id: entry.id, on });
  const setEntryCycle = (entry: TxEntry, cycleUs: number) =>
    void run({
      type: "set_entry_cycle",
      ch: entry.channel,
      id: entry.id,
      cycle_us: cycleUs,
    });
  const setEntryFd = (entry: TxEntry, fd: boolean) =>
    void run({ type: "set_entry_fd", ch: entry.channel, id: entry.id, fd });
  const setEntryBrs = (entry: TxEntry, brs: boolean) =>
    void run({ type: "set_entry_brs", ch: entry.channel, id: entry.id, brs });
  const setEntryHex = (entry: TxEntry, text: string) =>
    void run({ type: "set_entry_hex", ch: entry.channel, id: entry.id, text });
  const addEntry = (ch: number, id: number) =>
    void run({ type: "add_entry", ch, id });
  const removeEntry = (entry: TxEntry) =>
    void run({ type: "remove_entry", ch: entry.channel, id: entry.id });
  const simulateBus = (ch: number) =>
    void run({ type: "simulate_bus_nodes", ch });
  const addTrigger = (
    kind: string,
    seed?: {
      ch?: number;
      id?: number;
      ext?: boolean;
      bus?: number;
      slot?: number;
      signal_key?: string;
    },
  ) => void run({ type: "add_trigger", kind, ...seed });
  const setTriggerEnabled = (index: number, on: boolean) =>
    void run({ type: "set_trigger_enabled", index, on });
  const removeTrigger = (index: number) =>
    void run({ type: "remove_trigger", index });
  const duplicateTrigger = (index: number) =>
    void run({ type: "duplicate_trigger", index });
  const rearmTriggers = () => void run({ type: "rearm_triggers" });
  const rearmTrigger = (index: number) =>
    void run({ type: "rearm_trigger", index });
  const editTriggerCommand = (edit: TriggerEdit): Command => ({
    type: "edit_trigger",
    index: edit.index,
    kind: edit.kind,
    ch: edit.ch,
    id: edit.id,
    ext: edit.ext,
    signal: edit.signal,
    threshold: edit.threshold,
    rising: edit.rising,
    bus: edit.bus,
    slot: edit.slot,
    key: edit.key,
    derived_id: edit.derivedId,
    action: edit.action,
    recorder: edit.recorder,
    send_ch: edit.sendCh,
    send_id: edit.sendId,
    sys_var_key: edit.sysVarKey,
    sys_var_value: edit.sysVarValue,
    script_name: edit.scriptName,
    script_value: edit.scriptValue,
    send_frame: edit.sendFrame,
    send_data: edit.sendData,
    someip_method: edit.someipMethod ?? 0,
    someip_client: edit.someipClient ?? 0,
    someip_session: edit.someipSession ?? 0,
    someip_type: edit.someipType ?? 0,
    cond_someip_method: edit.condSomeipMethod,
    cond_someip_type: edit.condSomeipType,
    someip_values: edit.someipValues,
    offset: edit.offset,
    mask: edit.mask,
    value: edit.value,
    vlan: edit.vlan,
    pre_frames: edit.preFrames,
    post_frames: edit.postFrames,
    cooldown_ms: edit.cooldownMs,
    max_fires: edit.maxFires,
  });
  const editTrigger = (edit: TriggerEdit) => void run(editTriggerCommand(edit));

  const exportTriggers = () => {
    const file = buildTriggerFile(
      state?.triggers ?? [],
      state?.buses ?? [],
    );
    const blob = new Blob([JSON.stringify(file, null, 2)], {
      type: "application/json",
    });
    const url = URL.createObjectURL(blob);
    triggerDownload(url, `triggers-${new Date().toISOString().slice(0, 10)}.rxtriggers`);
    window.setTimeout(() => URL.revokeObjectURL(url), 0);
    showToast(`Exported ${file.triggers.length} rules`);
  };

  const importTriggers = async (text: string) => {
    let raw: unknown;
    try {
      raw = JSON.parse(text);
    } catch {
      setTriggerImportError("That file is not valid JSON");
      return;
    }
    const parsed = parseTriggerFile(raw);
    if ("error" in parsed) {
      setTriggerImportError(parsed.error);
      return;
    }
    const resolved = resolveTriggerFile(
      parsed.file,
      state?.buses ?? [],
    );
    if (resolved.rules.length === 0) {
      setTriggerImportError(
        resolved.skipped[0] ?? "No rules could be imported",
      );
      return;
    }
    setTriggerImportError("");
    const base = state?.triggers.length ?? 0;
    for (let i = 0; i < resolved.rules.length; i += 1) {
      const rule = resolved.rules[i];
      await run({ type: "add_trigger", kind: rule.kind });
      await run(editTriggerCommand(triggerEditOf(rule, base + i)));
      await run({
        type: "set_trigger_enabled",
        index: base + i,
        on: rule.enabled,
      });
    }
    const suffix = resolved.skipped.length
      ? ` · skipped ${resolved.skipped.length}: ${resolved.skipped.join("; ")}`
      : "";
    showToast(`Imported ${resolved.rules.length} rules${suffix}`);
  };
  const triggerFromTrace = (frame: Frame) => {
    if (frame.kind === "can") {
      addTrigger("id", { ch: frame.bus, id: frame.id, ext: frame.extended });
      showToast("Trigger added for this CAN ID");
    } else if (frame.kind === "fr") {
      addTrigger("fr_frame", { bus: frame.bus, slot: frame.id });
      showToast("Trigger added for this FlexRay slot");
    } else if (frame.kind === "eth") {
      addTrigger("eth_flow", { bus: frame.bus, id: frame.id });
      showToast("Trigger added for this Ethernet flow");
    } else {
      reportFailure("This frame type has no trigger condition");
      return;
    }
    openTriggers();
  };
  const triggerFromSignal = (key: string) => {
    if (
      !key.startsWith("sig:can:") &&
      !key.startsWith("sig:fr:") &&
      !key.startsWith("sig:eth:") &&
      !key.startsWith("derived:") &&
      !key.startsWith("sysvar:")
    ) {
      reportFailure("This signal has no trigger condition");
      return;
    }
    addTrigger("signal", { signal_key: key });
    showToast("Trigger added for this signal");
    openTriggers();
  };
  const setTriggerLimits = (limits: TriggerLimits) =>
    void run({
      type: "set_trigger_limits",
      pre_frames: limits.preFrames,
      post_frames: limits.postFrames,
      marker_cap: limits.markerCap,
    });

  const mainMessagesFor = (window: number) => {
    if (!windowConnected("messages", window)) return [];
    const filter = filterForWindow("messages", window);
    const rows = state?.messages ?? [];
    const view = messageViewFor(window);
    const needle = view.query.trim().toLowerCase();
    const measurement =
      filter && filter.text.trim()
        ? measurementFilterPredicate(filter.text)
        : null;
    const messageFilter = messageFilterPredicate(view.filter);
    const hasMessageFilter = filterActive(view.filter);
    if (view.bus === "all" && !measurement && !hasMessageFilter && !needle) {
      return rows;
    }
    const visible =
      view.bus === "all"
        ? rows
        : rows.filter((row) => row.busName === view.bus);
    return visible.filter(
      (row) =>
        (!measurement ||
          measurement({
            kind: row.kind,
            ch: row.bus,
            id: row.id,
            ext: row.extended,
          })) &&
        messageFilter(row) &&
        (!needle ||
          row.name.toLowerCase().includes(needle) ||
          row.addr.toLowerCase().includes(needle) ||
          row.busName.toLowerCase().includes(needle)),
    );
  };

  const writeRows = useMemo(() => {
    const rows = state?.write ?? [];
    const needle = writeQuery.trim().toLowerCase();
    if (writeKind === "all" && !needle) return rows;
    return rows.filter((row) => {
      if (writeKind !== "all" && row.kind !== writeKind) return false;
      return !needle || row.text.toLowerCase().includes(needle);
    });
  }, [state?.write, writeKind, writeQuery]);

  const lowerStats = useMemo(() => {
    const rows = state?.stats ?? [];
    const needle = panelQuery.trim().toLowerCase();
    const statsFilterMatch = statsFilterPredicate(statsFilter);
    if (!needle && !filterActive(statsFilter)) return rows;
    return rows.filter(
      (row) =>
        statsFilterMatch(row) &&
        (!needle ||
          row.label.toLowerCase().includes(needle) ||
          row.bus.toLowerCase().includes(needle)),
    );
  }, [state?.stats, panelQuery, statsFilter]);

  const visibleRowsFor = (window: number) => {
    const enabled = windowConnected("trace", window);
    if (!enabled) return [];
    const filter = filterForWindow("trace", window) ?? null;
    const view = traceViewFor(window);
    const measurementFilter = filter && filter.text.trim() ? filter : null;
    const viewFilter = filterActive(view.filter) ? view.filter : null;
    const cached = visibleRowsCache.current.get(window);
    if (
      cached &&
      cached.rows === traceRows &&
      cached.query === view.query &&
      cached.bus === view.bus &&
      cached.viewFilter === viewFilter &&
      cached.measurementFilter === measurementFilter &&
      cached.enabled === enabled
    ) {
      return cached.result;
    }
    let result: Frame[];
    if (!measurementFilter && !viewFilter && view.query.trim() === "") {
      result =
        view.bus === "all"
          ? traceRows
          : traceRows.filter((frame) => frame.busName === view.bus);
    } else {
      const measurement = measurementFilter
        ? measurementFilterPredicate(measurementFilter.text)
        : null;
      const predicate = traceQueryPredicate(view.query);
      const traceFilter = traceFilterPredicate(viewFilter);
      result = traceRows.filter(
        (frame) =>
          (view.bus === "all" || frame.busName === view.bus) &&
          (!measurement ||
            measurement({
              kind: frame.kind,
              ch: frame.bus,
              id: frame.id,
              ext: frame.extended,
            })) &&
          traceFilter(frame) &&
          predicate(frame),
      );
    }
    visibleRowsCache.current.set(window, {
      rows: traceRows,
      query: view.query,
      bus: view.bus,
      viewFilter,
      measurementFilter,
      enabled,
      result,
    });
    return result;
  };
  const traceFilterKeyFor = (window: number) => {
    const view = traceViewFor(window);
    return JSON.stringify([
      view.query,
      view.bus,
      view.filter,
      filterForWindow("trace", window)?.text ?? "",
      windowConnected("trace", window),
    ]);
  };

  const canControl = Boolean(state) && online && !busy;
  const measuring = state?.measuring ?? false;
  const needsLog = state?.runMode === "Replay" && !state?.log;
  const noBuses = state ? state.buses.length === 0 : false;
  const attachedBuses =
    state?.buses.filter(
      (bus) =>
        bus.can?.attached ||
        bus.flexray?.attached ||
        Boolean(bus.ethernet?.attached),
    ).length ?? 0;
  const replaying = state?.runMode === "Replay";
  const runModeLabel = replaying ? "Replay" : "Simulation";
  const startBlocked = !state || !online
    ? "Waiting for the bus core"
    : busy
      ? "Another command is still running"
      : needsLog
        ? "Choose a recording in Setup → Replay setup first"
        : !replaying && noBuses
          ? "Add a bus or create a sample project first"
          : measuring
            ? "Measurement is already running"
            : "";
  const stopBlocked = !state || !online
    ? "Waiting for the bus core"
    : busy
      ? "Another command is still running"
      : !measuring
        ? "Measurement is not running"
        : "";
  const recordActive = Boolean(state?.recording) && measuring;
  const recordArmed = Boolean(state?.recording) && !measuring;
  const projectFolder = (() => {
    const path = state?.projectPath;
    if (!path) return null;
    const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
    return cut > 0 ? path.slice(0, cut) : null;
  })();
  const busLive = !replaying && Boolean(state?.realBus) && attachedBuses > 0;
  const startReplayIfNeeded = async (): Promise<boolean> => {
    if (measuring) return true;
    return run({ type: "start" });
  };
  const playReplayFor = async (durationUs: number) => {
    if (!(await startReplayIfNeeded())) return;
    await run({ type: "replay_play_for", duration_us: durationUs });
  };
  const playReplayTo = async (targetUs: number) => {
    if (!(await startReplayIfNeeded())) return;
    await run({ type: "replay_play_to", target_us: targetUs });
  };
  const chooseRunMode = (offline: boolean) => {
    const target = offline ? "replay" : "simulation";
    if (state?.runMode !== target) {
      void run({ type: "set_run_mode", mode: target });
    }
  };
  const latest = state?.series.length
    ? state.series[state.series.length - 1]
    : undefined;
  const session = state
    ? [state.project || "Untitled", state.log].filter(Boolean).join(" · ")
    : "";
  const projectRecents = useMemo(() => {
    const all = [...(state?.recentProjects ?? []), ...localRecentProjects];
    return all
      .filter((path, index) => all.indexOf(path) === index)
      .slice(0, 6);
  }, [state?.recentProjects, localRecentProjects]);
  const recentLogs = (state?.recentLogs ?? []).filter(Boolean).slice(0, 6);

  const emptyWorkspace = (
    <EmptyState
      workspace
      title="No buses yet"
      hint="Open a project or recording, create a sample, or add a bus to get started."
      actions={
        <>
          <button
            type="button"
            class="primary"
            onClick={() => void openProjectPicker()}
          >
            Open project…
          </button>
          <button
            type="button"
            onClick={() => void openRecordingPicker()}
          >
            Open recording…
          </button>
          <button
            type="button"
            onClick={() => void createSampleProject()}
          >
            Sample project
          </button>
          <button type="button" onClick={openBuses}>
            Add bus…
          </button>
        </>
      }
    >
      {projectRecents.length > 0 && (
        <div class="empty-recent">
          <span>Recent projects</span>
          {projectRecents.slice(0, 3).map((path) => (
            <button
              type="button"
              key={path}
              title={path}
              onClick={() => loadProject(path)}
            >
              {baseName(path)}
            </button>
          ))}
        </div>
      )}
      {recentLogs.length > 0 && (
        <div class="empty-recent">
          <span>Recent recordings</span>
          {recentLogs.slice(0, 3).map((path) => (
            <button
              type="button"
              key={path}
              title={path}
              onClick={() => void openLogPath(path)}
            >
              {baseName(path)}
            </button>
          ))}
        </div>
      )}
    </EmptyState>
  );
  const replayText =
    state?.replayPosUs != null && state?.replayTotalUs != null
      ? `${(state.replayPosUs / 1e6).toFixed(2)} / ${(state.replayTotalUs / 1e6).toFixed(2)} s`
      : "";
  // Channels this replay carries but drops because no bus answers to their
  // number. The map itself lives in Setup → Replay; the bar only flags it.
  const replayDropped = replayMapTotals(
    state?.replayMap ?? { can: [], fr: [], eth: [] },
  ).dropped;
  const seriesByKey = useMemo(
    () => new Map(signals.map((signal) => [signal.key, signal])),
    [signals],
  );
  const seriesForKeys = (keys: string[]): SignalSeries[] => {
    const out: SignalSeries[] = [];
    for (const key of keys) {
      const series = seriesByKey.get(key);
      if (series) out.push(series);
    }
    return out;
  };
  const chartKeysFor = (window: number) => graphicSeries[window]?.chart ?? [];
  const readKeysFor = (window: number) => graphicSeries[window]?.read ?? [];
  const chartSeriesFor = (window: number) => seriesForKeys(chartKeysFor(window));
  const readSeriesFor = (window: number) => seriesForKeys(readKeysFor(window));
  const chartSeries = chartSeriesFor(firstGraphicId);
  const signalRanges = useMemo(() => {
    const ranges: Record<string, { min: number; max: number }> = {};
    for (const channel of catalog?.channels ?? []) {
      for (const message of channel.messages) {
        for (const signal of message.signals) {
          if (signal.max > signal.min) {
            ranges[signal.key] = { min: signal.min, max: signal.max };
          }
        }
      }
    }
    return ranges;
  }, [catalog]);
  const signalMeta = useMemo(() => {
    const meta = new Map<
      string,
      { frame: string; path: string; unit: string }
    >();
    for (const channel of catalog?.channels ?? []) {
      for (const message of channel.messages) {
        for (const signal of message.signals) {
          meta.set(signal.key, {
            frame: message.frame ?? message.name,
            path: `${message.name} / ${signal.name}`,
            unit: signal.unit,
          });
        }
      }
    }
    return meta;
  }, [catalog]);
  const signalRows = (series: SignalSeries[], window: number) => {
    const view = signalViewFor(window);
    const needle = view.query.trim().toLowerCase();
    const filter = filterForWindow("signals", window);
    if (!windowConnected("signals", window)) return [];
    const measurement =
      filter && filter.text.trim()
        ? measurementFilterPredicate(filter.text)
        : null;
    const signalFilter = signalFilterPredicate(view.filter);
    if (!needle && !measurement && !filterActive(view.filter)) return series;
    return series.filter((signal) => {
      if (measurement) {
        const hit = findCatalogSignal(catalog, signal.key);
        if (
          !hit ||
          !measurement({
            kind: hit.channel.kind,
            ch: hit.channel.index,
            id: hit.message.id,
            ext: hit.message.extended,
          })
        ) {
          return false;
        }
      }
      const meta = signalMeta.get(signal.key);
      const row = {
        name: signal.name,
        bus: signal.bus,
        unit: signal.unit || meta?.unit || "",
        frame: meta?.frame,
        path: meta?.path,
      };
      if (
        needle &&
        ![row.name, row.bus, row.unit, row.frame, row.path].some((text) =>
          text?.toLowerCase().includes(needle),
        )
      ) {
        return false;
      }
      return signalFilter(row);
    });
  };
  const visibleChartSeriesFor = (window: number) =>
    signalRows(chartSeriesFor(window), window);
  const visibleReadSeriesFor = (window: number) =>
    signalRows(readSeriesFor(window), window);
  const cursorSeriesFor = (window: number) => [
    ...visibleChartSeriesFor(window),
    ...visibleReadSeriesFor(window),
  ];
  const readRangeFor = (window: number) => {
    let first = Number.POSITIVE_INFINITY;
    let last = 0;
    for (const signal of visibleReadSeriesFor(window)) {
      const start = signal.points[0]?.[0];
      const end = signal.points[signal.points.length - 1]?.[0];
      if (typeof start === "number") first = Math.min(first, start);
      if (typeof end === "number") last = Math.max(last, end);
    }
    return Number.isFinite(first) && last > first ? { first, last } : null;
  };
  const cursorSeries = cursorSeriesFor(firstGraphicId);
  const selectedKeys = new Set(chartKeysFor(pickerGraphicWindow));
  const readKeys = new Set(readKeysFor(pickerGraphicWindow));
  // Observer rows already carry the canonical `sig:` key (the same spelling
  // the catalog and commands use), so the pickers check the right box.
  const valuesWindows = state?.values ?? [];
  const stateWindows = state?.states ?? [];
  const firstValuesId = valuesWindows[0]?.id ?? 0;
  const firstStateId = stateWindows[0]?.id ?? 0;
  const panelInstances = [
    ...valuesWindows.map((window) => ({
      kind: "values" as const,
      id: window.id,
      name: window.name,
      count: window.rows.length,
    })),
    ...stateWindows.map((window) => ({
      kind: "state" as const,
      id: window.id,
      name: window.name,
      count: window.rows.length,
    })),
    ...traceInstances.map((window) => ({
      kind: "trace" as const,
      id: window.id,
      name: window.name,
    })),
    ...messageInstances.map((window) => ({
      kind: "messages" as const,
      id: window.id,
      name: window.name,
    })),
    ...graphicInstances.map((window) => ({
      kind: "signals" as const,
      id: window.id,
      name: window.name,
    })),
  ];
  useEffect(() => {
    if (!pendingNewPanel) return;
    const list = pendingNewPanel === "values" ? valuesWindows : stateWindows;
    if (list.length === 0) return;
    const latest = list[list.length - 1];
    revealPanel(
      panelRef(pendingNewPanel === "values" ? "values" : "state", latest.id),
    );
    setPendingNewPanel(null);
  }, [pendingNewPanel, valuesWindows, stateWindows]);
  const slotRefs = panelsFor(dock).map(parsePanelRef);
  const focusedRef = slotRefs[focusedSlot];
  const valuesOnScreen = slotRefs
    .filter((ref) => ref?.kind === "values")
    .map((ref) => ref?.window || firstValuesId);
  const activeValuesId =
    focusedRef?.kind === "values"
      ? focusedRef.window || firstValuesId
      : (valuesOnScreen[0] ?? firstValuesId);
  const statesOnScreen = slotRefs
    .filter((ref) => ref?.kind === "state")
    .map((ref) => ref?.window || firstStateId);
  const activeStateId =
    focusedRef?.kind === "state"
      ? focusedRef.window || firstStateId
      : (statesOnScreen[0] ?? firstStateId);

  const valueRowsFor = (window: number) => {
    const found =
      valuesWindows.find((entry) => entry.id === window) ?? valuesWindows[0];
    return found?.rows ?? [];
  };
  const valueKeysFor = (window: number) =>
    new Set(valueRowsFor(window).map((row) => row.key));
  const visibleValueRowsFor = (window: number) => {
    const filter = filterForWindow("values", window);
    const rows = valueRowsFor(window);
    const measurement =
      filter && filter.text.trim()
        ? measurementFilterPredicate(filter.text)
        : null;
    const measured = measurement ? rows.filter((row) => measurement(row)) : rows;
    return filterSignalRows(measured, valuesQuery, valuesFilter);
  };
  const valuesEnabledFor = (window: number) =>
    windowConnected("values", window);
  const valuesColumnsFor = (window: number) =>
    (valuesWindows.find((entry) => entry.id === window) ?? valuesWindows[0])
      ?.columns ?? 1;
  const signalsEnabledFor = (window: number) =>
    windowConnected("signals", window);
  const traceEnabledFor = (window: number) =>
    windowConnected("trace", window);
  const messagesEnabledFor = (window: number) =>
    windowConnected("messages", window);
  const stateEnabledFor = (window: number) =>
    windowConnected("state", window);
  const stateRowsFor = (window: number) => {
    const found =
      stateWindows.find((entry) => entry.id === window) ?? stateWindows[0];
    return found?.rows ?? [];
  };
  const stateKeysFor = (window: number) =>
    new Set(stateRowsFor(window).map((row) => row.key));
  const stateWindowSFor = (window: number) =>
    (stateWindows.find((entry) => entry.id === window) ?? stateWindows[0])
      ?.timeWindowS ?? 20;
  const visibleStateRowsFor = (window: number) => {
    const needle = stateQuery.trim().toLowerCase();
    const filter = filterForWindow("state", window);
    const rows = stateRowsFor(window);
    const measurement =
      filter && filter.text.trim()
        ? measurementFilterPredicate(filter.text)
        : null;
    const stateFilterMatch = signalFilterPredicate(stateFilter);
    if (!needle && !measurement && !filterActive(stateFilter)) return rows;
    return rows.filter((row) => {
      if (measurement && !measurement(row)) return false;
      const meta = signalMeta.get(row.key);
      const unit = meta?.unit;
      const frame = row.frame ?? meta?.frame;
      const path = meta?.path ?? frame;
      if (
        needle &&
        ![row.name, row.bus, unit, frame, path].some((text) =>
          text?.toLowerCase().includes(needle),
        )
      ) {
        return false;
      }
      return stateFilterMatch({
        name: row.name,
        bus: row.bus,
        unit,
        frame,
        path,
      });
    });
  };
  const valueKeys = valueKeysFor(activeValuesId);
  const exportRange = useMemo(() => {
    const labels = cursorLabels(chartCursors);
    const a = chartCursors[labels.indexOf("A")];
    const b = chartCursors[labels.indexOf("B")];
    if (!a || !b) return null;
    const fromUs = Math.round(Math.min(a.t, b.t) * 1e6);
    const toUs = Math.round(Math.max(a.t, b.t) * 1e6);
    return fromUs >= 0 && toUs > 0 && fromUs < toUs
      ? { fromUs, toUs }
      : null;
  }, [chartCursors]);
  // Derived channels are ordinary core subscriptions now, so the chart
  // series and every observer row include them without synthesis here.
  const chartLatestS = useMemo(
    () =>
      signals.reduce((latest, signal) => {
        const point = signal.points[signal.points.length - 1];
        return point ? Math.max(latest, point[0]) : latest;
      }, 0),
    [signals],
  );
  const chartCenterS =
    signalView.endS !== null
      ? signalView.endS - signalView.windowS / 2
      : chartLatestS;

  const downloadChartCsvFor = (
    graphicWindow: number,
    fromS: number,
    toS: number,
  ) => {
    const csv = buildAlignedCsv(cursorSeriesFor(graphicWindow), fromS, toS);
    const url = URL.createObjectURL(new Blob([csv], { type: "text/csv" }));
    triggerDownload(
      url,
      `signals-${fromS.toFixed(3)}-${toS.toFixed(3)}.csv`,
    );
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
    showToast(
      `CSV downloaded · ${chartKeysFor(graphicWindow).length} signals`,
    );
  };

  const openExplorer = () => {
    revealPanel("trace");
    setExplorerOpen((open) => !open);
    if (!catalog) void loadCatalog();
  };

  const addExplorerChart = (
    _channel: CatalogChannel,
    _message: CatalogMessage,
    signal: CatalogSignal,
  ) => {
    const window = activeGraphicWindow();
    if (!chartKeysFor(window).includes(signal.key)) {
      setSeriesKey(window, signal.key, "chart");
    }
    announceHidden("signals");
  };

  const addExplorerValues = (
    channel: CatalogChannel,
    message: CatalogMessage,
    signal: CatalogSignal,
  ) => {
    if (!valueKeysFor(activeValuesId).has(signal.key)) {
      void run({
        type: "add_value",
        window: activeValuesId,
        kind: channel.kind,
        ch: channel.index,
        id: message.id,
        ext: message.extended,
        frame: message.frame,
        name: signal.name,
      });
    }
    announceHidden("values");
  };

  const dropCatalogSignal = (event: DragEvent, target: string) => {
    event.preventDefault();
    if (target !== "signals" && target !== "values") {
      return;
    }
    const key =
      event.dataTransfer?.getData("application/x-roxy-signal") ??
      event.dataTransfer?.getData("text/plain") ??
      "";
    const hit = findCatalogSignal(catalog, key);
    if (!hit) return;
    if (target === "values") {
      addExplorerValues(hit.channel, hit.message, hit.signal);
    } else {
      addExplorerChart(hit.channel, hit.message, hit.signal);
    }
  };

  const applyReference = (data: ReferenceData): string | null => {
    const mapped = mapReferenceColumns(
      data.columns,
      chartSeriesFor(referenceWindow),
    );
    const count = Object.keys(mapped).length;
    if (count === 0) {
      return "Reference has no columns matching the chart signals";
    }
    setReferenceFor(referenceWindow, { ...data, series: mapped });
    setReferenceOpen(false);
    showToast(`Reference ${data.name} · ${count} signals`);
    return null;
  };

  const clearReference = () => {
    setReferenceFor(referenceWindow, null);
    setReferenceOpen(false);
    void sendCommand({ type: "clear_reference" }).catch(() => {});
    showToast("Reference removed");
  };

  const openReference = (window: number) => {
    setReferenceWindow(window);
    setReferenceOpen(true);
  };

  const signalSignature = chartSeries.map((signal) => signal.key).join("|");

  useEffect(() => {
    if (!reference) return;
    setReference((old) =>
      old
        ? { ...old, series: mapReferenceColumns(old.columns, chartSeries) }
        : old,
    );
    // Only a lane set change needs remapping; sample updates do not.
  }, [signalSignature]);

  const addPaletteCursor = () => {
    if (cursorSeries.length === 0) {
      reportFailure("No signals to measure");
      return;
    }
    let last = 0;
    for (const signal of cursorSeries) {
      const point = signal.points[signal.points.length - 1];
      if (point) last = Math.max(last, point[0]);
    }
    const end = signalView.endS ?? last;
    addChartCursor(end - signalView.windowS / 2);
    announceHidden("signals");
  };

  const paletteCommands: PaletteCommand[] = [
    {
      id: "open-replay",
      label: "Open replay list…",
      group: "Open",
      hint: "Choose the recording Replay plays",
      run: openReplay,
    },
    {
      id: "open-buses",
      label: "Open Buses…",
      group: "Open",
      hint: "DBCs, adapters, rates and node roles",
      run: openBuses,
    },
    {
      id: "open-generator",
      label: "Open Generator…",
      group: "Open",
      hint: "Messages, cycles and signal sources",
      run: openGenerator,
    },
    {
      id: "open-triggers",
      label: "Open Triggers…",
      group: "Open",
      hint: "Conditions, actions and recording limits",
      run: openTriggers,
    },
    {
      id: "open-variables",
      label: "Open Variables…",
      group: "Open",
      hint: "System values and computed channels",
      run: () => openVariables(),
    },
    {
      id: "open-scripts",
      label: "Open Scripts…",
      group: "Open",
      hint: "Node scripts and their logs",
      run: openScripts,
    },
    {
      id: "pick-signals",
      label: "Choose chart signals…",
      group: "Signals",
      hint: "Choose and order the Signals lanes",
      run: openPicker,
    },
    {
      id: "open-dbc",
      label: "Open DBC explorer",
      group: "Signals",
      hint: "Search the database and add lanes or watches",
      run: openExplorer,
    },
    {
      id: "reference-csv",
      label: "Overlay reference CSV…",
      group: "Signals",
      hint: "Compare a previous aligned export with an offset",
      run: () => openReference(activeGraphicWindow()),
    },
    {
      id: "derived-signal",
      label: "New derived signal…",
      group: "Signals",
      hint: "Math channel over the selected signals",
      run: () => openVariables("computed"),
    },
    {
      id: "signal-event",
      label: "Find signal event…",
      group: "Signals",
      hint: "Jump between rising edges of a condition",
      run: () => setEventOpen(true),
    },
    {
      id: "add-cursor",
      label: "Add signal cursor",
      group: "Signals",
      hint: "Place a time cursor in the middle of the view",
      run: addPaletteCursor,
    },
    {
      id: "clear-cursors",
      label: "Clear signal cursors",
      group: "Signals",
      run: clearChartCursors,
    },
    {
      id: "copy-values",
      label: "Copy chart signals to Values",
      group: "Signals",
      run: () => void copyChartSelection("values"),
    },
    {
      id: "copy-state",
      label: "Copy chart signals to State",
      group: "Signals",
      run: () => void copyChartSelection("state"),
    },
    {
      id: "show-rate",
      label: "Show Rate",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("rate"),
    },
    {
      id: "show-signals",
      label: "Show Graphic",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("signals"),
    },
    {
      id: "show-values",
      label: "Show Values",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("values"),
    },
    {
      id: "show-state",
      label: "Show State",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("state"),
    },
    {
      id: "go-to-time",
      label: "Go to time…",
      group: "Time",
      hint: "Ctrl+G · Trace, chart and replay",
      run: () => setTimeJumpOpen(true),
    },
    ...(prevTriggerUs !== null
      ? [
          {
            id: "prev-trigger",
            label: "Go to previous trigger",
            group: "Time",
            hint: `${(prevTriggerUs / 1e6).toFixed(3)} s`,
            run: () => viewTimeUs(prevTriggerUs),
          },
        ]
      : []),
    ...(nextTriggerUs !== null
      ? [
          {
            id: "next-trigger",
            label: "Go to next trigger",
            group: "Time",
            hint: `${(nextTriggerUs / 1e6).toFixed(3)} s`,
            run: () => viewTimeUs(nextTriggerUs),
          },
        ]
      : []),
    {
      id: "view-trace",
      label: "Show Trace",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("trace"),
    },
    {
      id: "view-messages",
      label: "Show Messages",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("messages"),
    },
    {
      id: "show-statistics",
      label: "Show message statistics",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("statistics"),
    },
    {
      id: "show-bus",
      label: "Show bus load statistics",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("bus"),
    },
    {
      id: "show-spec",
      label: "Show Spec",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("spec"),
    },
    {
      id: "show-write",
      label: "Show Write log",
      group: "Pages",
      hint: "Focused slot",
      run: () => revealPanel("write"),
    },
    {
      id: "maximize-page",
      label: maximizedSlot === null ? "Maximize focused page" : "Restore page",
      group: "View",
      run: () => {
        setShellMode("standard");
        setMaximizedSlot((old) => (old === null ? focusedSlot : null));
      },
    },
    {
      id: "theme",
      label:
        theme === "dark" ? "Switch to light theme" : "Switch to dark theme",
      group: "View",
      run: () => setTheme(theme === "dark" ? "light" : "dark"),
    },
    ...(shellMode === "panel"
      ? []
      : LAYOUTS.map((layout) => ({
          id: `layout-${layout.id}`,
          label: `Layout: ${layout.label}`,
          group: "Layout",
          hint: layout.hint,
          run: () => applyDockLayout(layout.id),
        }))),
    ...(shellMode === "panel"
      ? []
      : [
          {
            id: "reset-layout",
            label: "Reset layout",
            group: "Layout",
            hint: "Panels, splitters and Trace columns",
            run: resetLayout,
          },
        ]),
    {
      id: "show-standard",
      label: "Show Standard workspace",
      group: "View",
      run: () => {
        setShellMode("standard");
        setMaximizedSlot(null);
      },
    },
    {
      id: "show-panel-page",
      label: "Show Panel page",
      group: "View",
      run: () => {
        setShellMode("panel");
        setMaximizedSlot(null);
        setExplorerOpen(false);
      },
    },
    ...(canControl && !measuring && !needsLog
      ? [
          {
            id: "start",
            label: "Start measurement",
            group: "Measurement",
            hint: "F9",
            run: () => void run({ type: "start" }),
          },
        ]
      : []),
    ...(canControl && measuring
      ? [
          {
            id: "stop",
            label: "Stop measurement",
            group: "Measurement",
            run: () => void run({ type: "stop" }),
          },
          {
            id: "pause",
            label: state?.tracePaused
              ? "Resume measurement"
              : "Pause measurement",
            group: "Measurement",
            run: () =>
              void run({ type: "pause", on: !state?.tracePaused }),
          },
        ]
      : []),
    {
      id: "help",
      label: "Shortcuts and about",
      group: "Help",
      run: openHelp,
    },
  ];

  const panelCtx = {
    state,
    emptyWorkspace,
    theme,
    setDock,
    maximizedSlot,
    setMaximizedSlot,
    dock,
    setTheme,
    traceEpoch,
    traceQueryFor: (window: number) => traceViewFor(window).query,
    traceBusFor: (window: number) => traceViewFor(window).bus,
    traceFilterFor: (window: number) => traceViewFor(window).filter,
    traceColumnsFor: (window: number) =>
      traceViewFor(window).columns as TraceColumnPrefs,
    traceFilterKeyFor,
    setTraceQueryFor: (window: number, value: string) =>
      updateTraceView(window, { query: value }),
    setTraceBusFor: (window: number, value: string) =>
      updateTraceView(window, { bus: value }),
    setTraceFilterFor: (window: number, value: FilterNode) =>
      updateTraceView(window, { filter: value }),
    setTraceColumnsFor: (window: number, value: TraceColumnPrefs) =>
      updateTraceView(window, { columns: value }),
    traceJump,
    setTraceJump,
    traceRows,
    explorerOpen,
    openExplorer,
    openExport,
    openReplay,
    openBuses,
    canControl,
    run,
    showMessageInTrace,
    showInTrace,
    filterLibrary,
    setFilterLibrary,
    traceAtTop,
    traceNewCount,
    traceTopRef,
    placeChartCursor,
    setChartCursorAt,
    addFrameSignals,
    addFrameSignal,
    goToTimeUs,
    triggerFromTrace,
    setTraceAtTop,
    setTraceNewCount,
    catalog,
    catalogLoading,
    catalogError,
    activeChartKeys: new Set(chartKeysFor(activeGraphicWindow())),
    valueKeys,
    addExplorerChart,
    addExplorerValues,
    setExplorerOpen,
    messageQueryFor: (window: number) => messageViewFor(window).query,
    messageBusFor: (window: number) => messageViewFor(window).bus,
    messageFilterFor: (window: number) => messageViewFor(window).filter,
    messageColumnsFor: (window: number) => messageViewFor(window).columns,
    setMessageQueryFor: (window: number, value: string) =>
      updateMessageView(window, { query: value }),
    setMessageBusFor: (window: number, value: string) =>
      updateMessageView(window, { bus: value }),
    setMessageFilterFor: (window: number, value: FilterNode) =>
      updateMessageView(window, { filter: value }),
    setMessageColumnsFor: (window: number, value: unknown) =>
      updateMessageView(window, { columns: value }),
    showToast,
    allMessagesExpanded,
    setAllMessagesExpanded,
    chartPalette,
    latest,
    signalsQueryFor: (window: number) => signalViewFor(window).query,
    signalsFilterFor: (window: number) => signalViewFor(window).filter,
    chartSeriesFor,
    setSignalsQueryFor: (window: number, value: string) =>
      updateSignalView(window, { query: value }),
    setSignalsFilterFor: (window: number, value: FilterNode) =>
      updateSignalView(window, { filter: value }),
    readSeriesFor,
    signalOverlay,
    setSignalOverlay,
    openReferenceFor: openReference,
    referenceFor,
    chartExportRefFor,
    openPicker,
    moveSignal,
    chartSignalAction,
    triggerFromSignal,
    measuring,
    yModesFor,
    setYModeFor,
    signalRanges,
    downloadChartCsvFor,
    exportRange,
    setExportKind,
    setExportOpen,
    valuesQuery,
    valuesFilter,
    valuesWindows,
    firstValuesId,
    valueRowsFor,
    visibleValueRowsFor,
    valuesEnabledFor,
    valuesColumnsFor,
    signalsEnabledFor,
    firstGraphicId,
    graphicIds: graphicInstances.map((entry) => entry.id),
    visibleChartSeriesFor,
    visibleReadSeriesFor,
    cursorSeriesFor,
    readRangeFor,
    graphicViewFor,
    graphicCursorsFor,
    updateGraphicView,
    addGraphicCursor,
    moveGraphicCursor,
    removeGraphicCursor,
    clearGraphicCursors,
    traceEnabledFor,
    messagesEnabledFor,
    firstTraceId,
    firstMessageId,
    traceIds: traceInstances.map((entry) => entry.id),
    messageIds: messageInstances.map((entry) => entry.id),
    visibleRowsFor,
    mainMessagesFor,
    setValuesQuery,
    setValuesFilter,
    openValuesPicker,
    setValueStyle,
    removeDerived,
    stateQuery,
    stateFilter,
    stateWindows,
    firstStateId,
    stateRowsFor,
    visibleStateRowsFor,
    stateWindowSFor,
    stateEnabledFor,
    setStateQuery,
    setStateFilter,
    openStatePicker,
    stateRowRule,
    stateRowRemove,
    lowerStats,
    panelQuery,
    statsFilter,
    setPanelQuery,
    setStatsFilter,
    statsColumns,
    setStatsColumns,
    writeRows,
    writeKind,
    setWriteKind,
    writeQuery,
    setWriteQuery,
    panelInstances,
    setFocusedSlot,
    dropCatalogSignal,
    setDockDrag,
    sideRef,
    setShellMode,
    setPanelEditing,
    updatePanelBook,
    reportError: reportFailure,
    clearError: dismissFailure,
    openWindowFilter,
    panelBook,
    activePage,
    setPageConfirmDelete,
    shellMode,
    setPageMenuMode,
    setPageMenu,
    pageRename,
    setPageRename,
    pageConfirmDelete,
  };

  // panels.tsx only imports this type; there is no runtime cycle.
  const valuesPickerId = valuesPicker ? valuesPicker : firstValuesId;
  const statePickerId = statePicker ? statePicker : firstStateId;

  const panels = createPanelRenderers(panelCtx);
  const activeReference = referenceFor(referenceWindow);
  const {
    renderDock,
    showStandard,
    showPanelPage,
    newPanelPage,
    openPageMenuAt,
    openPageMenu,
    commitPageRename,
    duplicatePage,
    exportPage,
    importPanelPage,
    deletePage,
    runPanelAction,
  } = panels;

  const pageWriteTargets = useMemo<PanelWriteTarget[]>(() => {
    const targets: PanelWriteTarget[] = [];
    for (const channel of catalog?.channels ?? []) {
      // Every protocol the catalog names can take a setpoint; CAN writes a
      // frame, FlexRay and Ethernet inject one session frame.
      for (const message of channel.messages) {
        for (const signal of message.signals) {
          targets.push({
            key: signal.key,
            min: signal.max > signal.min ? signal.min : null,
            max: signal.max > signal.min ? signal.max : null,
            unit: signal.unit,
          });
        }
      }
    }
    return targets;
  }, [catalog]);

  const pageView = useMemo<PanelView>(
    () => ({
      signals,
      sysvars: state?.sysvars ?? [],
      bandSets: state?.bandSets ?? [],
      writeTargets: pageWriteTargets,
      someipServices: state?.someipServices ?? [],
      frameBuses: (state?.buses ?? [])
        .filter((bus) => bus.kind === "can")
        .map((bus) => ({ index: bus.index, name: bus.name })),
      frBuses: (state?.buses ?? [])
        .filter((bus) => bus.kind === "flexray")
        .map((bus) => ({ index: bus.index, name: bus.name })),
      ethBuses: (state?.buses ?? [])
        .filter((bus) => bus.kind === "ethernet")
        .map((bus) => ({ index: bus.index, name: bus.name })),
      ethFrames: (catalog?.channels ?? [])
        .filter((channel) => channel.kind === "eth")
        .flatMap((channel) =>
          channel.messages.map((message) => ({
            bus: channel.index,
            name: message.frame ?? message.name,
            length: message.length ?? null,
          })),
        ),
      frameDefs: (catalog?.channels ?? []).flatMap(
        (channel): PanelFrameDef[] => {
        const signals = (message: (typeof channel.messages)[number]) =>
          message.signals.map((signal) => ({
            name: signal.name,
            unit: signal.unit,
            min: signal.min,
            max: signal.max,
            initial: signal.initial,
          }));
        if (channel.kind === "can") {
          return channel.messages.map((message) => ({
            protocol: "can" as const,
            bus: channel.index,
            id: message.id,
            extended: message.extended,
            name: message.name,
            signals: signals(message),
          }));
        }
        if (channel.kind === "fr") {
          return channel.messages.map((message) => ({
            protocol: "fr" as const,
            bus: channel.index,
            slot: message.id,
            name: message.name,
            signals: signals(message),
          }));
        }
        return channel.messages.map((message) => ({
          protocol: "eth" as const,
          bus: channel.index,
          frame: message.frame ?? message.name,
          name: message.frame ?? message.name,
          signals: signals(message),
        }));
      }),
    }),
    [signals, state?.sysvars, state?.buses, state?.someipServices, pageWriteTargets, catalog],
  );

  // Setpoint readback: subscribe each written signal as a Read signal so its
  // live value reaches the tile. Keys added here are removed again when the
  // last setpoint stops using them, unless the user also reads/plots them.
  const panelReadKeys = useRef(
    new Map<string, { select: Command; unselect: Command }>(),
  );
  useEffect(() => {
    // A project/log switch resets the core's subscriptions; forget what this
    // session owned so the next run re-subscribes what the pages reference.
    panelReadKeys.current.clear();
  }, [state?.workspaceRev]);
  const panelSetpointSources = useMemo(() => {
    const keys = new Set<string>();
    for (const page of panelBook.pages) {
      for (const widget of page.widgets) {
        if (
          widget.kind === "setpoint" &&
          panelSetpointTarget(widget) === "signal" &&
          widget.source.trim()
        ) {
          keys.add(widget.source);
        }
      }
    }
    return [...keys];
  }, [panelBook]);
  useEffect(() => {
    const wanted = new Set(panelSetpointSources);
    for (const key of wanted) {
      if (panelReadKeys.current.has(key)) continue;
      if (signals.some((series) => series.key === key)) continue;
      const found = findCatalogSignal(catalog, key);
      if (!found) continue;
      const select = catalogSignalCommand(
        found.channel,
        found.message,
        found.signal,
        true,
      );
      const unselect = catalogSignalCommand(
        found.channel,
        found.message,
        found.signal,
        null,
      );
      panelReadKeys.current.set(key, { select, unselect });
      void run(select);
    }
    for (const [key, commands] of [...panelReadKeys.current]) {
      if (wanted.has(key)) continue;
      panelReadKeys.current.delete(key);
      const series = signals.find((entry) => entry.key === key);
      const userRead = readSignals.some((spec) => spec.key === key);
      if (series?.read && !userRead) void run(commands.unselect);
    }
  }, [panelSetpointSources, catalog, signals, readSignals, run]);

  const pageActionContext = useMemo<PanelActionContext>(
    () => ({
      online,
      measuring: state?.measuring ?? false,
      paused: state?.tracePaused ?? false,
      scriptActions: runningPanelActions(state?.scripts ?? []),
    }),
    [online, state?.measuring, state?.tracePaused, state?.scripts],
  );

  const pageSourceOptions = useMemo(
    () => panelSourceOptions(pageView, derivedDefs.map((def) => def.name)),
    [pageView, derivedDefs],
  );

  const pageSysVarOptions = useMemo(
    () =>
      pageView.sysvars.map(
        (variable) => `${variable.namespace}::${variable.name}`,
      ),
    [pageView],
  );

  const pageActionNames = useMemo(() => {
    const names = new Set<string>();
    for (const script of state?.scripts ?? []) {
      for (const name of script.panelActions) names.add(name);
    }
    return [...names].sort((a, b) => a.localeCompare(b));
  }, [state?.scripts]);

  const togglePageSysVar = (
    widget: PanelToggle,
    on: boolean,
  ): string | null => {
    const known = findPanelSysVar(widget.sysvar, pageView);
    if (!known) {
      return `Undefined sysvar ${widget.sysvar}`;
    }
    void run({
      type: "set_sys_var",
      namespace: known.namespace,
      name: known.name,
      value: on ? 1 : 0,
    });
    return null;
  };

  const setPageNumber = (
    widget: PanelSetpoint,
    value: number,
  ): string | null => {
    const known = findPanelSysVar(widget.sysvar, pageView);
    if (!known) {
      return `Undefined sysvar ${widget.sysvar}`;
    }
    const next = clampPanelNumber(value, known.min, known.max);
    if (next !== known.value) {
      void run({
        type: "set_sys_var",
        namespace: known.namespace,
        name: known.name,
        value: next,
      });
    }
    const action = widget.panelAction?.trim();
    if (action) {
      void run({ type: "run_panel_action", name: action, value: next });
    }
    return null;
  };

  const writePageSignal = (
    widget: PanelSetpoint,
    value: number,
  ): string | null => {
    if (!widget.source) {
      return "This setpoint has no signal";
    }
    void run({ type: "panel_write_signal", source: widget.source, value });
    const action = widget.panelAction?.trim();
    if (action) {
      void run({ type: "run_panel_action", name: action, value });
    }
    return null;
  };

  return (
    <div class={`app ${state && !online ? "offline" : ""}`}>
      <header class="topbar">
        <div class="brand">
          <MenuButton
            className="brand-menu"
            buttonClass="logo"
            ariaLabel="Roxy CAN menu"
            title="Menu"
            menuClass="app-menu-brand"
            menuLabel="Roxy CAN"
            label="R"
          >
            {(close) => (
              <>
                <button
                  type="button"
                  role="menuitem"
                  title="Pick a .rxproj on this machine"
                  onClick={() => {
                    close();
                    void openProjectPicker();
                  }}
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M1.5 4.5h4l1.5 2h7v6.5h-12.5z" />
                    <path d="M10 9.5l2 2 2-2M12 11.5v-4" />
                  </svg>
                  <span>Open project…</span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  title="Choose an ASC, BLF or PCAP recording and play it"
                  onClick={() => {
                    close();
                    void openRecordingPicker();
                  }}
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M2 8h2l1.5-4 3 8 2-6 1.5 2H14" />
                  </svg>
                  <span>Open recording…</span>
                </button>
                {projectRecents.length > 0 && (
                  <>
                    <div class="brand-menu-label">Recent projects</div>
                    {projectRecents.slice(0, 4).map((path) => (
                      <button
                        type="button"
                        role="menuitem"
                        key={path}
                        title={path}
                        onClick={() => {
                          loadProject(path);
                          close();
                        }}
                      >
                        <svg viewBox="0 0 16 16" aria-hidden="true">
                          <path d="M3 2.5h6l3 3v8H3z" />
                          <path d="M9 2.5v3h3" />
                        </svg>
                        <span class="brand-menu-name">{baseName(path)}</span>
                      </button>
                    ))}
                  </>
                )}
                {recentLogs.length > 0 && (
                  <>
                    <div class="brand-menu-label">Recent recordings</div>
                    {recentLogs.slice(0, 4).map((path) => (
                      <button
                        type="button"
                        role="menuitem"
                        key={path}
                        title={path}
                        onClick={() => {
                          close();
                          void openLogPath(path);
                        }}
                      >
                        <svg viewBox="0 0 16 16" aria-hidden="true">
                          <path d="M2 8h2l1.5-4 3 8 2-6 1.5 2H14" />
                        </svg>
                        <span class="brand-menu-name">{baseName(path)}</span>
                      </button>
                    ))}
                  </>
                )}
                <button
                  type="button"
                  role="menuitem"
                  title="Write a file-based sample project to a folder and open it"
                  onClick={() => {
                    close();
                    void createSampleProject();
                  }}
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M1.5 4.5h4l1.5 2h7v6.5h-12.5z" />
                    <path d="M8 8v4M6 10h4" />
                  </svg>
                  <span>Sample project</span>
                </button>
                <div class="brand-menu-sep" />
                <button
                  type="button"
                  role="menuitem"
                  title="Save the current project; asks for a file when untitled"
                  onClick={() => {
                    close();
                    if (state?.projectPath) void saveProject(null);
                    else void saveProjectAs();
                  }}
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M3 2.5h8l2 2v9H3z" />
                    <path d="M5.5 2.5v4h5v-4M5.5 13v-4h5v4" />
                  </svg>
                  <span>Save project</span>
                  {dirty && <span class="brand-menu-state">unsaved</span>}
                </button>
                <button
                  type="button"
                  role="menuitem"
                  title="Save the current project under a new name"
                  onClick={() => {
                    close();
                    void saveProjectAs();
                  }}
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M2.5 2.5h8l2 2v6h-10z" />
                    <path d="M4.5 2.5v4h4v-4M10 12.5h4M12 10.5v4" />
                  </svg>
                  <span>Save project as…</span>
                </button>
                <div class="brand-menu-sep" />
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    setHelpOpen(true);
                    close();
                  }}
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <rect x="1.5" y="4" width="13" height="8" rx="1.5" />
                    <path d="M4 6.5h.01M6.5 6.5h.01M9 6.5h.01M11.5 6.5h.01M4 9.5h8" />
                  </svg>
                  <span>Shortcuts</span>
                  <span class="brand-menu-state">?</span>
                </button>
                <button
                  type="button"
                  role="menuitemcheckbox"
                  aria-checked={theme === "dark"}
                  onClick={() => {
                    setTheme(theme === "dark" ? "light" : "dark");
                    close();
                  }}
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M13 10.2A5.6 5.6 0 0 1 5.8 3a5.5 5.5 0 1 0 7.2 7.2z" />
                  </svg>
                  <span>Dark mode</span>
                  <span class="brand-menu-state">
                    {theme === "dark" ? "On" : "Off"}
                  </span>
                </button>
                <div class="brand-menu-sep" />
                <button
                  type="button"
                  role="menuitem"
                  title="Stop the roxy-can web server and exit"
                  onClick={() => {
                    close();
                    requestExit();
                  }}
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M8 2v5" />
                    <path d="M4.8 4.8a4.5 4.5 0 1 0 6.4 0" />
                  </svg>
                  <span>Exit</span>
                </button>
              </>
            )}
          </MenuButton>
          <div class="brand-text">
            <h1>
              Roxy CAN
              <span
                class={`presence ${online ? "on" : "off"}`}
                title={
                  online
                    ? "Connected to the local bus core; this is not a running measurement"
                    : "Reconnecting to the local bus core"
                }
              >
                <span class="dot" />
                <span class="presence-word">
                  {online ? "connected" : "reconnecting"}
                </span>
              </span>
              {recordActive && <span class="rec-badge">REC</span>}
            </h1>
            <div
              class="brand-project"
              title={
                state?.projectPath
                  ? state.projectPath
                  : "Open the R menu to open or create a project"
              }
            >
              <span>
                {state
                  ? state.buses.length === 0
                    ? "no buses · open a project or create a sample"
                    : session ||
                      `${state.channels.length} buses · ${state.channels.map((c) => c.name).join(", ")}`
                  : "connecting to the bus core"}
              </span>
            </div>
          </div>
        </div>
        <div class="view-switch-shell">
          {pageOverflow.left && (
            <button
              type="button"
              class="page-scroll"
              title="Scroll Panel pages left"
              aria-label="Scroll Panel pages left"
              onClick={() =>
                pageSwitchRef.current?.scrollBy({
                  left: -120,
                  behavior: "smooth",
                })
              }
            >
              ‹
            </button>
          )}
          <div
            ref={pageSwitchRef}
            class="view-switch"
            role="group"
            aria-label="Workspace and panel pages"
          >
          <button
            type="button"
            class={shellMode !== "panel" ? "on" : ""}
            title="Standard workspace: layouts, Trace, Messages and the analysis panels"
            onClick={showStandard}
          >
            Standard
          </button>
          {panelBook.pages.map((entry) =>
            pageRename?.id === entry.id ? (
              <input
                key={entry.id}
                class="view-tab-rename"
                autoFocus
                value={pageRename.name}
                maxLength={40}
                onInput={(event) =>
                  setPageRename({
                    id: entry.id,
                    name: (event.target as HTMLInputElement).value,
                  })
                }
                onBlur={commitPageRename}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    commitPageRename();
                  } else if (event.key === "Escape") {
                    event.preventDefault();
                    event.stopPropagation();
                    setPageRename(null);
                  }
                }}
              />
            ) : (
              <button
                key={entry.id}
                type="button"
                data-page-id={entry.id}
                class={
                  shellMode === "panel" && entry.id === activePage.id ? "on" : ""
                }
                title={`${entry.name} — click to open; right-click for page actions`}
                onClick={() => showPanelPage(entry.id)}
                onContextMenu={(event) => openPageMenu(event, entry.id)}
                onKeyDown={(event) => {
                  if (
                    event.key !== "ContextMenu" &&
                    !(event.shiftKey && event.key === "F10")
                  ) {
                    return;
                  }
                  event.preventDefault();
                  const rect = event.currentTarget.getBoundingClientRect();
                  openPageMenuAt(entry.id, rect.left, rect.bottom + 4);
                }}
              >
                {entry.name}
              </button>
            ),
          )}
          <button
            type="button"
            class="view-add"
            style={{ padding: "0" }}
            title="New Panel page"
            aria-label="New Panel page"
            onClick={newPanelPage}
          >
            +
          </button>
          </div>
          {pageOverflow.right && (
            <button
              type="button"
              class="page-scroll"
              title="Scroll Panel pages right"
              aria-label="Scroll Panel pages right"
              onClick={() =>
                pageSwitchRef.current?.scrollBy({
                  left: 120,
                  behavior: "smooth",
                })
              }
            >
              ›
            </button>
          )}
        </div>
        <div class="actions">
          {shellMode === "panel" ? (
            <button
              type="button"
              class={`mini topbar-edit ${panelEditing ? "on" : ""}`}
              aria-pressed={panelEditing}
              title={
                panelEditing
                  ? "Finish editing and run the Panel"
                  : "Edit the Panel: move controls and change properties"
              }
              onClick={() => setPanelEditing((old) => !old)}
            >
              {panelEditing ? "Done" : "Edit"}
            </button>
          ) : (
            <MenuButton
              className="top-menu layout-menu"
              menuClass="app-menu-top layout-panel"
              menuLabel="Layout"
              title="Choose a page layout; each page then picks its own panel"
              ariaLabel="Layout"
              label={
                <>
                  <span class="layout-glyph" aria-hidden="true">
                    ▦
                  </span>
                  <span class="layout-menu-label">Layout</span>
                  <span class="top-menu-caret" aria-hidden="true">
                    ▾
                  </span>
                </>
              }
            >
            {(close) => (
              <>
                <div class="app-menu-group">Presets</div>
                {LAYOUTS.map((layout) => (
                  <button
                    type="button"
                    key={layout.id}
                    class={dock.layout === layout.id ? "on" : ""}
                    aria-pressed={dock.layout === layout.id}
                    title={layout.hint}
                    onClick={() => {
                      applyDockLayout(layout.id);
                      close();
                    }}
                  >
                    <span class="layout-check">
                      {dock.layout === layout.id ? "✓" : ""}
                    </span>
                    <span class="menu-copy">
                      <strong>{layout.label}</strong>
                      <small>{layout.hint}</small>
                    </span>
                  </button>
                ))}
                <div class="app-menu-sep" />
                <button
                  type="button"
                  onClick={() => {
                    close();
                    openPages();
                  }}
                >
                  <span class="layout-check" />
                  <span class="menu-copy">
                    <strong>Pages…</strong>
                    <small>Instances, filters and recorders</small>
                  </span>
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setDock((old) => resetLayoutPanels(old));
                    setMaximizedSlot(null);
                    showToast("Panels reset for this layout");
                    close();
                  }}
                >
                  <span class="layout-check" />
                  <span>Reset this layout's panels</span>
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setDock(defaultDock());
                    setFocusedSlot(0);
                    setMaximizedSlot(null);
                    showToast("Layouts reset");
                    close();
                  }}
                >
                  <span class="layout-check" />
                  <span>Reset all layouts</span>
                </button>
              </>
            )}
          </MenuButton>
          )}
          <button
            type="button"
            class="buses-button"
            disabled={!online}
            title="Attach adapters, bind descriptions and set bit rates"
            onClick={openBuses}
          >
            Buses
          </button>
          <MenuButton
            className="top-menu run-mode-menu"
            menuClass="app-menu-top mode-panel"
            menuLabel="Run mode"
            disabled={!online}
            title={
              replaying
                ? "Run mode: Replay — the active recording supplies traffic; Bus mode is wire-free in replay"
                : "Run mode: Simulation — generators supply traffic; Bus mode (Local only / Real bus) controls the wire"
            }
            label={
              <>
                {runModeLabel}
                <span class="top-menu-caret" aria-hidden="true">
                  ▾
                </span>
              </>
            }
          >
            {(close) => (
              <>
                <button
                  type="button"
                  role="menuitemradio"
                  aria-checked={!replaying}
                  onClick={() => {
                    chooseRunMode(false);
                    close();
                  }}
                >
                  <span class="menu-check" aria-hidden="true">
                    {!replaying ? "✓" : ""}
                  </span>
                  <span class="menu-copy">
                    <strong>Simulation</strong>
                    <small>Generators supply traffic; Bus mode is Local only or Real bus.</small>
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitemradio"
                  aria-checked={replaying}
                  onClick={() => {
                    chooseRunMode(true);
                    close();
                  }}
                >
                  <span class="menu-check" aria-hidden="true">
                    {replaying ? "✓" : ""}
                  </span>
                  <span class="menu-copy">
                    <strong>Replay</strong>
                    <small>The active recording supplies traffic; Bus mode is wire-free.</small>
                  </span>
                </button>
                <div class="app-menu-sep" />
                <button
                  type="button"
                  role="menuitem"
                  title="Choose an ASC, BLF or PCAP recording and play it"
                  onClick={() => {
                    close();
                    void openRecordingPicker();
                  }}
                >
                  <span class="menu-check" aria-hidden="true" />
                  <span class="menu-copy">
                    <strong>Choose recording…</strong>
                    <small>Pick a log file and start playback</small>
                  </span>
                </button>
              </>
            )}
          </MenuButton>
          <MenuButton
            className="top-menu"
            menuClass="app-menu-top"
            menuLabel="Setup"
            disabled={!online}
            label={
              <>
                Setup
                <span class="top-menu-caret" aria-hidden="true">
                  ▾
                </span>
              </>
            }
          >
            {(close) => (
              <>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    close();
                    openGenerator();
                  }}
                >
                  Generator
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    close();
                    openTriggers();
                  }}
                >
                  Triggers
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    close();
                    openVariables();
                  }}
                >
                  Variables
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    close();
                    openScripts();
                  }}
                >
                  Scripts
                </button>

                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    close();
                    openReplay();
                  }}
                >
                  Replay setup
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    close();
                    setHistoryBudgetOpen(true);
                  }}
                >
                  History memory
                </button>
              </>
            )}
          </MenuButton>
          <button
            type="button"
            class="primary transport-button icon-btn"
            aria-label="Start measurement"
            disabled={Boolean(startBlocked)}
            title={startBlocked || "Start measurement"}
            onClick={() => void run({ type: "start" })}
          >
            <UiIcon name="play" />
          </button>
          <button
            type="button"
            class="transport-button icon-btn"
            aria-label="Stop measurement"
            disabled={Boolean(stopBlocked)}
            title={stopBlocked || "Stop measurement"}
            onClick={() => void run({ type: "stop" })}
          >
            <UiIcon name="stop" />
          </button>
          <button
            type="button"
            class="transport-button pause-button icon-btn"
            aria-label={state?.tracePaused ? "Resume measurement" : "Pause measurement"}
            disabled={!canControl || !measuring}
            title={
              measuring
                ? state?.tracePaused
                  ? "Resume measurement"
                  : "Pause measurement"
                : "Measurement is not running"
            }
            onClick={() => void run({ type: "pause", on: !state?.tracePaused })}
          >
            <UiIcon name={state?.tracePaused ? "play" : "pause"} />
          </button>
        </div>
      </header>
      {appFailure && (
        <div class="app-error-strip" role="alert">
          <span title={appFailure.message}>{appFailure.message}</span>
          {appFailure.openWrite && (
            <button
              type="button"
              class="mini strip-action"
              title="Open the Write log for details"
              onClick={() => {
                revealPanel("write");
                dismissFailure();
              }}
            >
              Open Write
            </button>
          )}
          <button
            type="button"
            class="mini"
            title="Dismiss this message"
            aria-label="Dismiss error"
            onClick={dismissFailure}
          >
            ×
          </button>
        </div>
      )}
      <input
        ref={pageImportInput}
        type="file"
        accept=".rxpanel,.json,application/json"
        hidden
        onChange={(event) => {
          const file = event.currentTarget.files?.[0];
          if (file) void importPanelPage(file);
          event.currentTarget.value = "";
        }}
      />
      {pageMenu && (
        <ContextMenu
          x={pageMenu.x}
          y={pageMenu.y}
          label="Panel page actions"
          className="page-tab-menu"
          focusKey={pageMenuMode}
          onClose={() => {
            setPageMenu(null);
            setPageConfirmDelete(null);
          }}
        >
          {pageMenuMode === "move" ? (
            <>
              <div class="app-menu-group">Move To</div>
              {panelBook.pages.map((entry, index) => {
                const current = entry.id === pageMenu.id;
                return (
                  <button
                    key={entry.id}
                    type="button"
                    role="menuitem"
                    class="page-move-option"
                    disabled={current}
                    title={entry.name}
                    onClick={() => {
                      updatePanelBook(
                        movePanelPage(panelBook, pageMenu.id, index),
                      );
                      setPageMenu(null);
                    }}
                  >
                    {index + 1}. {entry.name}
                    {current ? " (current)" : ""}
                  </button>
                );
              })}
              <div class="page-menu-sep" role="separator" />
              <button
                type="button"
                role="menuitem"
                onClick={() => setPageMenuMode("menu")}
              >
                ‹ Back
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  const page = panelBook.pages.find(
                    (entry) => entry.id === pageMenu.id,
                  );
                  setPageMenu(null);
                  if (!page) return;
                  setPageRename({ id: page.id, name: page.name });
                }}
              >
                Rename page
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => duplicatePage(pageMenu.id)}
              >
                Duplicate page
              </button>
              <button
                type="button"
                role="menuitem"
                disabled={panelBook.pages.length <= 1}
                onClick={() => setPageMenuMode("move")}
              >
                Move To
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setPageMenu(null);
                  pageImportInput.current?.click();
                }}
              >
                Import page…
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => exportPage(pageMenu.id)}
              >
                Export page
              </button>
              <div class="page-menu-sep" role="separator" />
              <button
                type="button"
                role="menuitem"
                class={pageConfirmDelete === pageMenu.id ? "danger" : undefined}
                disabled={panelBook.pages.length <= 1}
                onClick={() => deletePage(pageMenu.id)}
              >
                {pageConfirmDelete === pageMenu.id
                  ? "Delete page and controls?"
                  : "Delete page"}
              </button>
            </>
          )}
        </ContextMenu>
      )}

      <StatsBar
        state={state}
        error={error}
        recordActive={recordActive}
        recordArmed={recordArmed}
        replaying={replaying}
        attachedBuses={attachedBuses}
        busLive={busLive}
        onOpenRecorders={() => openPages({ kind: "recorders" })}
      />

      {state?.runMode === "Replay" && state.log && (
        <ReplayBar
          state={state}
          replayText={replayText}
          replayDropped={replayDropped}
          replayForS={replayForS}
          replayTo={replayTo}
          prevTriggerUs={prevTriggerUs}
          nextTriggerUs={nextTriggerUs}
          onSpeed={(speed, fast) =>
            void run({ type: "set_replay_speed", speed, fast })
          }
          onForChange={setReplayForS}
          onPlayFor={() =>
            void playReplayFor(Math.round(replayForS * 1_000_000))
          }
          onPlayTo={(secs) =>
            void playReplayTo(Math.round(secs * 1_000_000))
          }
          onToChange={setReplayTo}
          onOpenChannels={openReplayChannels}
          onViewTime={viewTimeUs}
          onGoTo={goToTimeUs}
        />
      )}

      <main
        class={`workspace ${shellMode === "panel" ? "workspace-panel" : "workspace-dock"}`}
        ref={workspaceRef}
        onDragOver={(event) => {
          if (event.dataTransfer?.types.includes("Files")) {
            event.preventDefault();
          }
        }}
        onDrop={handleDrop}
      >
        {shellMode === "panel" ? (
          <PagePanel
            book={panelBook}
            revision={state?.workspaceRev ?? 0}
            toast={toast}
            sourceOptions={pageSourceOptions}
            sysvarOptions={pageSysVarOptions}
            actionNames={pageActionNames}
            view={pageView}
            actionContext={pageActionContext}
            theme={theme}
            editing={panelEditing}
            onEditing={setPanelEditing}
            onBook={updatePanelBook}
            onRun={runPanelAction}
            onToggle={togglePageSysVar}
            onSetNumber={setPageNumber}
            onWrite={writePageSignal}
            onNotice={showToast}
          />
        ) : (
          renderDock()
        )}
      </main>

      <footer class="statusbar">
        <span
          class={`state ${measuring ? "running" : "stopped"}`}
          title={`Measurement state; run mode is ${runModeLabel}`}
        >
          {measuring ? (state?.tracePaused ? "PAUSED" : "MEASURING") : "STOPPED"}
        </span>
        <span class="status-message">
          {replayText ||
            (measuring
              ? state?.log
                ? `${runModeLabel} · ${state.log}`
                : state?.project
                  ? `${runModeLabel} · ${state.project}`
                  : "simulated traffic · no project"
              : state?.status &&
                  !["stopped", "paused"].includes(state.status.toLowerCase())
                ? state.status
                : state?.project
                  ? `Ready · ${state.project}`
                  : "No project")}
        </span>
        {!measuring && startBlocked && (
          <span
            class="status-blocked"
            role="status"
            title={`Start is disabled: ${startBlocked}`}
          >
            {startBlocked}
          </span>
        )}
        <span class="spacer" />
        {toast && (
          <span class="toast" role="status" title={toast}>
            {toast}
          </span>
        )}
        <HostStatus />
      </footer>

      {globalMenu && (
        <ContextMenu
          x={globalMenu.x}
          y={globalMenu.y}
          label="Application actions"
          zIndex={100}
          items={[
            {
              label: "Start measurement",
              disabled: Boolean(startBlocked),
              title: startBlocked || "Start measurement",
              onSelect: () => void run({ type: "start" }),
            },
            {
              label: "Stop measurement",
              disabled: Boolean(stopBlocked),
              title: stopBlocked || "Stop measurement",
              onSelect: () => void run({ type: "stop" }),
            },
          ]}
          onClose={() => setGlobalMenu(null)}
        />
      )}

      {triggersOpen && (
        <TriggersModal
          triggers={state?.triggers ?? []}
          importError={triggerImportError}
          limits={
            state?.triggerLimits ?? {
              preFrames: 0,
              postFrames: 0,
              markerCap: 8,
            }
          }
          buses={state?.buses ?? []}
          txEntries={state?.tx ?? []}
          frEntries={state?.frTx ?? []}
          recorders={state?.recorders ?? []}
          catalog={catalog}
          catalogLoading={catalogLoading}
          derived={derivedDefs}
          sysvars={state?.sysvars ?? []}
          scripts={state?.scripts ?? []}
          onAdd={addTrigger}
          onToggle={setTriggerEnabled}
          onRemove={removeTrigger}
          onDuplicate={duplicateTrigger}
          onRearm={rearmTriggers}
          onRearmOne={rearmTrigger}
          onEdit={editTrigger}
          onLimits={setTriggerLimits}
          onExport={exportTriggers}
          onImport={(text) => void importTriggers(text)}
          onClose={() => {
            setTriggersOpen(false);
            setTriggerImportError("");
          }}
        />
      )}

      {generatorOpen && (
        <GeneratorModal
          entries={state?.tx ?? []}
          frTx={state?.frTx ?? []}
          blocks={state?.blocks ?? []}
          buses={(state?.buses ?? []).filter((bus) => bus.kind === "can")}
          frBuses={(state?.buses ?? [])
            .filter((bus) => bus.kind === "flexray")
            .map((bus) => ({
              index: bus.index,
              name: bus.name,
              cluster: bus.flexray?.cluster ?? "",
              cycleUs: bus.flexray?.cycleUs ?? 0,
              txSlots: bus.flexray?.txSlots ?? [],
            }))}
          catalog={catalog}
          catalogLoading={catalogLoading}
          catalogError={catalogError}
          onToggle={setEntryActive}
          onCycle={setEntryCycle}
          onFd={setEntryFd}
          onBrs={setEntryBrs}
          onHex={setEntryHex}
          onSource={(entry, src) =>
            void run({
              type: "set_entry_source",
              ch: entry.channel,
              id: entry.id,
              src,
            })
          }
          onClearSource={(entry, name) =>
            void run({
              type: "clear_entry_source",
              ch: entry.channel,
              id: entry.id,
              name,
            })
          }
          onPinSignal={(entry, name, value) =>
            void run({
              type: "pin_entry_signal",
              ch: entry.channel,
              id: entry.id,
              name,
              value,
            })
          }
          onAdd={addEntry}
          onRemove={removeEntry}
          onSimulate={simulateBus}
          onBlockAdd={(channel, name, path, node) =>
            void run({ type: "add_replay_block", channel, name, path, node })
          }
          onBlockToggle={(id, on) =>
            void run({ type: "set_replay_block_enabled", id, on })
          }
          onBlockEdit={(id, channel, name, path, node, ids) =>
            void run({
              type: "set_replay_block",
              id,
              channel,
              name,
              path,
              node,
              ids,
            })
          }
          onBlockDuplicate={(id) =>
            void run({ type: "duplicate_replay_block", id })
          }
          onBlockRemove={(id) =>
            void run({ type: "remove_replay_block", id })
          }
          onFrToggle={(entry, on) =>
            void run({
              type: "set_fr_entry_active",
              bus: entry.bus,
              slot: entry.slot,
              on,
            })
          }
          onFrCycle={(entry, cycleUs) =>
            void run({
              type: "set_fr_entry_cycle",
              bus: entry.bus,
              slot: entry.slot,
              cycle_us: cycleUs,
            })
          }
          onFrHex={(entry, text) =>
            void run({
              type: "set_fr_entry_hex",
              bus: entry.bus,
              slot: entry.slot,
              text,
            })
          }
          onFrAdd={(bus, slot) =>
            void run({ type: "add_fr_entry", bus, slot })
          }
          onFrRemove={(entry) =>
            void run({
              type: "remove_fr_entry",
              bus: entry.bus,
              slot: entry.slot,
            })
          }
          onClose={() => setGeneratorOpen(false)}
        />
      )}

      {busesOpen && (
        <BusesModal
          buses={state?.buses ?? []}
          projectFolder={projectFolder}
          realBus={busLive}
          wireLocked={replaying}
          hardware={hardware}
          loading={hardwareLoading}
          error={hardwareError}
          onRefresh={refreshHardware}
          onAddBus={addBus}
          onRemoveBus={removeBus}
          onRenameBus={renameBus}
          onSetRates={setBusRates}
          onAddDescription={addBusDescription}
          onRemoveDescription={removeBusDescription}
          arxmlScan={state?.arxmlScan ?? null}
          onScanArxml={scanArxml}
          onSetNodeRole={(bus, node, simulated) =>
            void run({ type: "set_node_role", bus, node, simulated })
          }
          onRemoveFr={(bus) => void run({ type: "remove_fr_bus", bus })}
          onRemoveEth={(bus) => void run({ type: "remove_eth_bus", bus })}
          onAttach={attachHardware}
          onDetach={detachHardware}
          onAttachFr={attachFrHardware}
          onDetachFr={detachFrHardware}
          onAttachEth={(bus, device) =>
            void run({ type: "attach_eth_port", bus, device })
          }
          onDetachEth={(bus) => void run({ type: "detach_eth_port", bus })}
          onSetReal={(real) => void run({ type: "set_bus_mode", real })}
          pendingDescription={pendingDescription}
          onClearPendingDescription={() => setPendingDescription(null)}
          onDropDescription={rememberDroppedDescription}
          onClose={() => {
            setBusesOpen(false);
            setPendingDescription(null);
          }}
        />
      )}

      {scriptsOpen && (
        <ScriptsModal
          buses={(state?.buses ?? []).filter((bus) => bus.kind === "can")}
          catalog={catalog}
          derived={derivedDefs}
          sysvars={state?.sysvars ?? []}
          theme={theme}
          onCommand={(command) => void run(command)}
          onClose={() => setScriptsOpen(false)}
        />
      )}

      {sysvarsOpen && (
        <VariablesModal
          vars={state?.sysvars ?? []}
          bandSets={state?.bandSets ?? []}
          onSaveBandSet={(set, oldId) =>
            void run({
              type: "define_band_set",
              id: set.id,
              name: set.name,
              bands: set.bands,
              old_id: oldId,
            })
          }
          onDeleteBandSet={(id) => {
            setPanelBook((book) => ({
              ...book,
              pages: book.pages.map((page) => ({
                ...page,
                widgets: page.widgets.map((widget) => {
                  const raw = widget as { labelSet?: string | null; bands?: unknown };
                  return raw.labelSet === id
                    ? ({
                        ...raw,
                        labelSet: undefined,
                        bands: undefined,
                      } as typeof widget)
                    : widget;
                }),
              })),
            }));
            setPanelDirty(true);
            void run({ type: "delete_band_set", id });
          }}
          onSetValue={(namespace, name, value) =>
            void run({ type: "set_sys_var", namespace, name, value })
          }
          onDefine={defineSysVar}
          onDelete={(namespace, name) =>
            void run({ type: "delete_sys_var", namespace, name })
          }
          theme={theme}
          derived={derivedDefs}
          derivedRefs={derivedReferences}
          onAddDerived={(definition) => {
            const exists = derivedDefs.some(
              (entry) => entry.id === definition.id,
            );
            saveDerived(
              exists
                ? derivedDefs.map((entry) =>
                    entry.id === definition.id ? definition : entry,
                  )
                : [...derivedDefs, definition],
            );
            showToast(
              exists
                ? `Computed ${definition.name} updated`
                : `Computed ${definition.name} added`,
            );
          }}
          onRemoveDerived={(id) =>
            saveDerived(derivedDefs.filter((definition) => definition.id !== id))
          }
          onRuleDerived={(definition) => {
            setSysvarsOpen(false);
            setDerivedRule(definition);
          }}
          onRecomputeDerived={() => {
            void run({ type: "recompute_derived" });
          }}
          initialTab={variablesTab}
          onClose={() => setSysvarsOpen(false)}
        />
      )}

      {pickerOpen && (
        <SignalPicker
          catalog={catalog}
          loading={catalogLoading}
          error={catalogError}
          selected={selectedKeys}
          read={readKeys}
          kinds={["can", "fr", "eth"]}
          onToggle={toggleSignal}
          onToggleMany={async (_channel, _message, signals, on) => {
            setSeriesKeys(
              pickerGraphicWindow,
              signals.map((signal) => signal.key),
              on ? "chart" : null,
            );
            const keys = new Set(signals.map((signal) => signal.key));
            setReadSignals((old) => old.filter((spec) => !keys.has(spec.key)));
            if (on) announceHidden("signals");
          }}
          chartBatchLimit={8}
          onReadToggle={toggleReadSignal}
          onCopyTo={copyChartSelection}
          derived={derivedDefs}
          sysvars={state?.sysvars ?? []}
          onDerivedToggle={toggleDerivedSignal}
          onDerivedReadToggle={toggleDerivedRead}
          onManageDerived={() => {
            setPickerOpen(false);
            openVariables("computed");
          }}
          onClose={() => setPickerOpen(false)}
        />
      )}

      {valuesPicker !== null && (
        <SignalPicker
          catalog={catalog}
          loading={catalogLoading}
          error={catalogError}
          selected={valueKeysFor(valuesPickerId)}
          title="Values signals"
          kinds={["can", "fr", "eth"]}
          derived={derivedDefs}
          sysvars={state?.sysvars ?? []}
          derivedToggleLabel="Show"
          onDerivedToggle={(definition, on) =>
            toggleDerivedObserver("values", definition, on, valuesPickerId)
          }
          onToggle={(channel, message, signal, on) =>
            void run(
              on
                ? {
                    type: "add_value",
                    window: valuesPickerId,
                    kind: channel.kind,
                    ch: channel.index,
                    id: message.id,
                    ext: message.extended,
                    frame: message.frame,
                    name: signal.name,
                  }
                : {
                    type: "remove_value",
                    window: valuesPickerId,
                    kind: channel.kind,
                    ch: channel.index,
                    id: message.id,
                    ext: message.extended,
                    frame: message.frame,
                    name: signal.name,
                  },
            )
          }
          onToggleMany={async (channel, message, signals, on) => {
            await applySignalBatch(signals, (signal) =>
              observerSignalCommand(
                channel,
                message,
                signal,
                "values",
                on,
                valuesPickerId,
              ),
            );
          }}
          onClose={() => setValuesPicker(null)}
        />
      )}

      {statePicker !== null && (
        <SignalPicker
          catalog={catalog}
          loading={catalogLoading}
          error={catalogError}
          selected={stateKeysFor(statePickerId)}
          watched={valueKeysFor(activeValuesId)}
          title="State signals"
          kinds={["can", "fr", "eth"]}
          derived={derivedDefs}
          sysvars={state?.sysvars ?? []}
          onDerivedToggle={(definition, on) =>
            toggleDerivedObserver("state", definition, on, statePickerId)
          }
          onToggle={(channel, message, signal, on) =>
            void run(
              on
                ? {
                    type: "add_state",
                    window: statePickerId,
                    kind: channel.kind,
                    ch: channel.index,
                    id: message.id,
                    ext: message.extended,
                    frame: message.frame,
                    name: signal.name,
                  }
                : {
                    type: "remove_state",
                    window: statePickerId,
                    kind: channel.kind,
                    ch: channel.index,
                    id: message.id,
                    ext: message.extended,
                    frame: message.frame,
                    name: signal.name,
                  },
            )
          }
          onToggleMany={async (channel, message, signals, on) => {
            await applySignalBatch(signals, (signal) =>
              observerSignalCommand(
                channel,
                message,
                signal,
                "state",
                on,
                statePickerId,
              ),
            );
          }}
          onClose={() => setStatePicker(null)}
        />
      )}

      {exportOpen && (
        <ExportModal
          initialKind={exportKind}
          range={exportRange}
          onExport={(kind, path, range) => {
            void run({
              type: "export",
              kind,
              path,
              ...(range
                ? { from_us: range.fromUs, to_us: range.toUs }
                : {}),
            });
            setExportOpen(false);
          }}
          onClose={() => setExportOpen(false)}
        />
      )}

      {valueStyle && (
        <ValueRowModal
          row={valueStyle.row}
          bandSets={state?.bandSets ?? []}
          onApply={(digits, bands, bandSetId) => {
            void run({
              type: "configure_value",
              window: valueStyle.window,
              key: valueStyle.row.key,
              digits,
              bands,
              // An empty string clears the binding; null means "keep it".
              band_set_id: bandSetId ?? "",
            });
            const name = state?.bandSets.find((set) => set.id === bandSetId)?.name;
            showToast(name ? `Applied band set ${name}` : "Band set removed from row");
            setValueStyle(null);
          }}
          onClose={() => setValueStyle(null)}
        />
      )}

      {stateRule && (
        <StateRuleModal
          signal={`${stateRule.row.name} · ${stateRule.row.bus}`}
          rule={stateRule.row.rule}
          bandSets={state?.bandSets ?? []}
          onApply={(bands, bandSetId) => {
            void run({
              type: "set_state_rule",
              window: stateRule.window,
              kind: stateRule.row.kind,
              ch: stateRule.row.ch,
              id: stateRule.row.id,
              ext: stateRule.row.ext,
              frame: stateRule.row.frame,
              name: stateRule.row.name,
              bands,
              band_set_id: bandSetId,
            });
            setStateRule(null);
          }}
          onClear={() => {
            void run({
              type: "clear_state_rule",
              window: stateRule.window,
              kind: stateRule.row.kind,
              ch: stateRule.row.ch,
              id: stateRule.row.id,
              ext: stateRule.row.ext,
              frame: stateRule.row.frame,
              name: stateRule.row.name,
            });
            setStateRule(null);
          }}
          onClose={() => setStateRule(null)}
        />
      )}

      {derivedRule && (
        <StateRuleModal
          signal={`${derivedRule.name} · Derived`}
          rule={
            derivedRule.bands.length > 0
              ? { bands: derivedRule.bands, bandSetId: derivedRule.bandSetId }
              : null
          }
          bandSets={state?.bandSets ?? []}
          onApply={(bands, bandSetId) => {
            saveDerived(
              derivedDefs.map((definition) =>
                definition.id === derivedRule.id
                  ? { ...definition, bands, bandSetId }
                  : definition,
              ),
            );
            setDerivedRule(null);
          }}
          onClear={() => {
            saveDerived(
              derivedDefs.map((definition) =>
                definition.id === derivedRule.id
                  ? { ...definition, bands: [], bandSetId: null }
                  : definition,
              ),
            );
            setDerivedRule(null);
          }}
          onClose={() => setDerivedRule(null)}
        />
      )}

      {helpOpen && <HelpModal onClose={() => setHelpOpen(false)} />}
      {historyBudgetOpen && (
        <HistoryBudgetModal
          bytes={state?.historyBudgetBytes ?? 1_000_000_000}
          onApply={(bytes) => {
            localStorage.setItem(HISTORY_BUDGET_KEY, String(bytes));
            historyBudgetSynced.current = true;
            void run({ type: "set_history_budget", bytes });
            setHistoryBudgetOpen(false);
          }}
          onClose={() => setHistoryBudgetOpen(false)}
        />
      )}

      {pagesOpen && (
        <PagesModal
          dock={dock}
          focus={pagesFocus}
          instances={panelInstances}
          recorders={state?.recorders ?? []}
          measurementFilters={measurementFilters}
          recorderFilters={recorderFilters}
          windowFilters={windowFilters}
          windowEnabled={windowEnabled}
          onPick={(ref) => {
            revealPanel(ref);
            setPagesOpen(false);
          }}
          onPickSlot={(ref, slot) => revealPanel(ref, slot)}
          onNew={onNewPanel}
          onRename={(kind, id, name) => {
            if (kind === "signals") {
              setGraphicInstances((old) =>
                old.map((entry) =>
                  entry.id === id ? { ...entry, name } : entry,
                ),
              );
            } else if (kind === "trace") {
              setTraceInstances((old) =>
                old.map((entry) =>
                  entry.id === id ? { ...entry, name } : entry,
                ),
              );
            } else if (kind === "messages") {
              setMessageInstances((old) =>
                old.map((entry) =>
                  entry.id === id ? { ...entry, name } : entry,
                ),
              );
            } else {
              void run({
                type:
                  kind === "values"
                    ? "rename_values_window"
                    : "rename_state_window",
                window: id,
                name,
              });
            }
          }}
          onDelete={(kind, id) => {
            if (kind === "signals") {
              const remaining = graphicInstances.filter(
                (entry) => entry.id !== id,
              );
              // The first Graphic keeps the top-level view/cursors; hand them
              // to the next instance so it does not lose its own timeline.
              const heir =
                id === firstGraphicId && remaining.length > 0
                  ? remaining[0].id
                  : null;
              if (heir !== null) {
                setSignalView(graphicViews[heir] ?? signalView);
                setChartCursors(graphicCursors[heir] ?? chartCursors);
                const view = extraSignalViews[heir] ?? signalViewFor(id);
                setSignalsQuery(view.query);
                setSignalsFilter(view.filter);
                setChartYModes(extraGraphicYModes[heir] ?? chartYModes);
                setReference(extraReferences[heir] ?? null);
              }
              delete chartExportRefs.current[id];
              const removed = graphicSeries[id];
              setGraphicInstances(remaining);
              setGraphicSeries((old) => {
                const next = { ...old };
                delete next[id];
                return next;
              });
              if (removed) {
                for (const key of [...removed.chart, ...removed.read]) {
                  const usedElsewhere = Object.entries(graphicSeries).some(
                    ([entryId, selection]) =>
                      Number(entryId) !== id &&
                      (selection.chart.includes(key) ||
                        selection.read.includes(key)),
                  );
                  if (!usedElsewhere) ensureGraphicSubscription(key, false);
                }
              }
              setGraphicViews((old) => {
                const next = { ...old };
                delete next[id];
                if (heir !== null) delete next[heir];
                return next;
              });
              setGraphicCursors((old) => {
                const next = { ...old };
                delete next[id];
                if (heir !== null) delete next[heir];
                return next;
              });
              setExtraSignalViews((old) => {
                const next = { ...old };
                delete next[id];
                if (heir !== null) delete next[heir];
                return next;
              });
              setExtraGraphicYModes((old) => {
                const next = { ...old };
                delete next[id];
                if (heir !== null) delete next[heir];
                return next;
              });
              setExtraReferences((old) => {
                const next = { ...old };
                delete next[id];
                if (heir !== null) delete next[heir];
                return next;
              });
            } else if (kind === "trace") {
              const remaining = traceInstances.filter(
                (entry) => entry.id !== id,
              );
              if (id === firstTraceId && remaining.length > 0) {
                const heir = remaining[0].id;
                const view = extraTraceViews[heir] ?? traceViewFor(id);
                setQuery(view.query);
                setTraceBus(view.bus);
                setTraceFilter(view.filter);
                setTraceColumns(view.columns as TraceColumnPrefs);
              }
              setTraceInstances(remaining);
              setExtraTraceViews((old) => {
                const next = { ...old };
                delete next[id];
                if (id === firstTraceId && remaining.length > 0) {
                  delete next[remaining[0].id];
                }
                return next;
              });
            } else if (kind === "messages") {
              const remaining = messageInstances.filter(
                (entry) => entry.id !== id,
              );
              if (id === firstMessageId && remaining.length > 0) {
                const heir = remaining[0].id;
                const view = extraMessageViews[heir] ?? messageViewFor(id);
                setMessageQuery(view.query);
                setMessageBus(view.bus);
                setMessageFilter(view.filter);
                setMessageColumns(view.columns);
              }
              setMessageInstances(remaining);
              setExtraMessageViews((old) => {
                const next = { ...old };
                delete next[id];
                if (id === firstMessageId && remaining.length > 0) {
                  delete next[remaining[0].id];
                }
                return next;
              });
            } else {
              void run({
                type:
                  kind === "values"
                    ? "remove_values_window"
                    : "remove_state_window",
                window: id,
              });
            }
          }}
          onNewRecorder={() =>
            void run({ type: "add_recorder", name: "" })
          }
          onToggleRecorder={(id) =>
            void run({ type: "toggle_recorder", id })
          }
          onRemoveRecorder={(id) =>
            void run({ type: "remove_recorder", id })
          }
          onRenameRecorder={(id, name) =>
            void run({ type: "rename_recorder", id, name })
          }
          onSetRecorderPath={(id, path) =>
            void run({ type: "set_recorder_path", id, path })
          }
          onSetRecorderFilter={(id, text) =>
            void run({ type: "set_recorder_filter", id, text })
          }
          onSetRecorderEnabled={setRecorderEnabled}
          onAddFilter={addMeasurementFilter}
          onUpdateFilter={updateMeasurementFilter}
          onDeleteFilter={deleteMeasurementFilter}
          onAssignFilter={assignRecorderFilter}
          onAssignWindowFilter={assignWindowFilter}
          onSetWindowEnabled={setWindowConnected}
          onClose={() => setPagesOpen(false)}
        />
      )}

      {sessionOpen && (
        <div class="modal-backdrop" onMouseDown={() => setSessionOpen(false)}>
          <div
            class="session-modal"
            role="dialog"
            aria-modal="true"
            aria-label="Replay"
            onMouseDown={(event) => event.stopPropagation()}
          >
            <ModalHeader
              title="Replay"
              onClose={() => setSessionOpen(false)}
            />
            <div class="session-body">
              <section class="session-task">
                <h3>Sources</h3>
                    <div class="replay-toolbar">
                      <button
                        type="button"
                        class="mini"
                        onClick={() => void addReplayFile()}
                      >
                        Add file…
                      </button>
                      <button
                        type="button"
                        class="mini"
                        onClick={() => void addReplayFolder()}
                      >
                        Add folder…
                      </button>
                      <button
                        type="button"
                        class="mini"
                        onClick={() => void run({ type: "refresh_replay_sources" })}
                      >
                        Refresh
                      </button>
                      <button
                        type="button"
                        class="mini"
                        disabled={!state?.log || Boolean(state?.replayAnalyzing)}
                        title={
                          !state?.log
                            ? "Select a recording first"
                            : state?.replayAnalyzing
                              ? state.replayProgress != null
                                ? `Analyzing ${Math.round(Math.min(1, Math.max(0, state.replayProgress)) * 100)}%`
                                : "The selected recording is being analyzed"
                              : "Read channel count, duration and frame count from the recording"
                        }
                        onClick={() => {
                          if (state?.log) {
                            const path =
                              state.replayRecordings.find(
                                (recording) => recording.name === state.log,
                              )?.path ?? state.log;
                            void run({
                              type: "analyze_replay",
                              path,
                            });
                          }
                        }}
                      >
                        {state?.replayAnalyzing
                          ? state.replayProgress != null
                            ? `Analyzing… ${Math.round(Math.min(1, Math.max(0, state.replayProgress)) * 100)}%`
                            : "Analyzing…"
                          : "Analyze"}
                      </button>
                      <span class="meta">
                        {state?.replayRecordings.length ?? 0} recording(s)
                      </span>
                    </div>
                    <div class="replay-sources">
                      {(state?.replayFolders ?? []).map((folder) => (
                        <span
                          class="replay-source-chip"
                          key={`folder:${folder}`}
                          title={folder}
                        >
                          <span class="kind">Folder</span>
                          <span class="path">{folder}</span>
                          <button
                            type="button"
                            title="Remove folder"
                            onClick={() =>
                              void run({
                                type: "remove_replay_source",
                                path: folder,
                                folder: true,
                              })
                            }
                          >
                            ×
                          </button>
                        </span>
                      ))}
                      {(state?.replayFiles ?? []).map((file) => (
                        <span
                          class="replay-source-chip"
                          key={`file:${file}`}
                          title={file}
                        >
                          <span class="kind">File</span>
                          <span class="path">{baseName(file)}</span>
                          <button
                            type="button"
                            title="Remove file"
                            onClick={() =>
                              void run({
                                type: "remove_replay_source",
                                path: file,
                                folder: false,
                              })
                            }
                          >
                            ×
                          </button>
                        </span>
                      ))}
                      {(state?.replayFolders.length ?? 0) === 0 &&
                        (state?.replayFiles.length ?? 0) === 0 && (
                          <span class="hint">
                            No saved sources. Add a folder to keep it with the
                            project.
                          </span>
                        )}
                    </div>
                  </section>

                  <section class="session-task">
                    <h3>Recordings</h3>
                    <div
                      class="replay-table"
                      role="table"
                      aria-label="Recordings"
                    >
                      <div class="replay-table-head" role="row">
                        <span>Active</span>
                        <span>Recording</span>
                        <span>Folder</span>
                        <span>Modified</span>
                        <span>Size</span>
                      </div>
                      {(state?.replayRecordings ?? []).length === 0 ? (
                        <p class="replay-source-empty">
                          No recordings found — add a folder or refresh.
                        </p>
                      ) : (
                        (state?.replayRecordings ?? []).map((file) => {
                          const active = Boolean(
                            state?.log &&
                              baseName(state.log).toLowerCase() ===
                                file.name.toLowerCase(),
                          );
                          return (
                            <div
                              class={`replay-table-row ${active ? "on" : ""}`}
                              role="row"
                              key={file.path}
                              title={file.path}
                            >
                              <span class="replay-check">
                                <input
                                  type="checkbox"
                                  checked={active}
                                  aria-label={`Use ${file.name} as the Replay source`}
                                  title={
                                    active
                                      ? "Active recording (press Start to play)"
                                      : "Use this recording as the Replay source; Start plays it"
                                  }
                                  onChange={() => {
                                    if (!active) void loadLog(file.path, false);
                                  }}
                                  onClick={(event) => {
                                    if (active) event.preventDefault();
                                  }}
                                />
                              </span>
                              <span class="replay-name">
                                <strong>{file.name}</strong>
                                <small>{file.path}</small>
                              </span>
                              <span class="replay-folder" title={file.folder}>
                                {file.folder || "—"}
                              </span>
                              <span class="replay-modified">
                                {shortDateTime(file.modifiedMs)}
                              </span>
                              <span class="replay-size">
                                {shortSize(file.size)}
                              </span>
                            </div>
                          );
                        })
                      )}
                    </div>
                    <label class="replay-option">
                      <input
                        type="checkbox"
                        checked={state?.replayGenerators ?? false}
                        disabled={measuring}
                        onChange={(event) =>
                          void run({
                            type: "set_replay_generators",
                            on: event.currentTarget.checked,
                          })
                        }
                      />
                      <span>
                        <strong>Run generators during replay</strong>
                        <small>
                          {measuring
                            ? "Stop the replay to change this."
                            : "Off by default. Entries whose IDs the log carries stay muted."}
                        </small>
                      </span>
                    </label>
                    <span class="task-state">
                      {state?.log
                        ? `Active recording: ${baseName(state.log)} · Start plays it`
                        : "Check a recording, then Start"}
                    </span>
                    {state?.replayAnalysis &&
                      state.log &&
                      baseName(state.replayAnalysis.path) === baseName(state.log) && (
                        <span class="task-state replay-analysis">
                          {state.replayAnalysis.durationUs != null
                            ? `${(state.replayAnalysis.durationUs / 1e6).toFixed(2)} s`
                            : "duration unknown"}
                          {" · "}
                          {state.replayAnalysis.frames.toLocaleString()} frames
                          {" · "}
                          {state.replayAnalysis.can.length} CAN /{" "}
                          {state.replayAnalysis.fr.length} FR /{" "}
                          {state.replayAnalysis.eth.length} ETH channel(s)
                        </span>
                      )}
                  </section>

                  <p class="hint">
                    Folders are saved with the project; Refresh rescans them.
                    The checked row is the Replay source.
                  </p>

                  <ReplayChannelMap
                    map={state?.replayMap ?? { can: [], fr: [], eth: [] }}
                    buses={state?.buses ?? []}
                    logName={state?.log ? baseName(state.log) : null}
                    onSet={(kind, raw, target) =>
                      void run({ type: "set_replay_channel", kind, raw, target })
                    }
                  />
            </div>
          </div>
        </div>
      )}
      {paletteOpen && (
        <CommandPalette
          commands={paletteCommands}
          onClose={() => setPaletteOpen(false)}
        />
      )}
      {eventOpen && (
        <EventJumpModal
          series={chartSeries}
          nowS={chartCenterS}
          onJump={(time) => viewTimeUs(Math.round(time * 1e6))}
          onClose={() => setEventOpen(false)}
        />
      )}
      {referenceOpen && (
        <ReferenceModal
          current={
            activeReference
              ? {
                  name: activeReference.name,
                  offsetS: activeReference.offsetS,
                  columns: activeReference.columns,
                }
              : null
          }
          onApply={applyReference}
          onClear={clearReference}
          onLoadLog={(path) => {
            setReferenceOpen(false);
            showToast("Loading reference…");
            void run({ type: "load_reference", path });
          }}
          onClose={() => setReferenceOpen(false)}
        />
      )}
      {timeJumpOpen && (
        <TimeJump
          maxS={traceRows.length > 0 ? traceRows[0].tUs / 1e6 : null}
          onGo={(seconds) => goToTimeUs(Math.round(seconds * 1e6))}
          onClose={() => setTimeJumpOpen(false)}
        />
      )}
      {pendingUnsaved && (
        <UnsavedDialog
          title={pendingUnsaved.title}
          message={pendingUnsaved.message}
          error={unsavedError}
          busy={unsavedBusy}
          saveLabel={pendingUnsaved.saveLabel}
          discardLabel={pendingUnsaved.discardLabel}
          onSave={() => void saveUnsavedAndContinue()}
          onDiscard={discardUnsavedAndContinue}
          onCancel={cancelUnsaved}
        />
      )}
      {confirmExit && (
        <ConfirmDialog
          title="Exit roxy-can"
          message={
            dirty
              ? "Unsaved project changes will not be saved. Stop the web server and exit?"
              : "Stop the web server and exit roxy-can?"
          }
          confirmLabel="Exit"
          danger
          showClose={false}
          onConfirm={() => {
            setConfirmExit(false);
            void run({ type: "shutdown" });
          }}
          onClose={() => setConfirmExit(false)}
        />
      )}
    </div>
  );
}
