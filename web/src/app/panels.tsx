import type { TraceColumnPrefs } from "../traceLayout";
import type { FilterRule, FilterGroup } from "../filterTree";
import type { Palette } from "../theme";
import type { Message, SeriesPoint, StatsRow, WriteLine } from "../types";
import type { PanelPage } from "../panelPage";
import type { MutableRef, StateUpdater } from "preact/hooks";
import type { ComponentChildren, JSX } from "preact";
import type {
  Catalog,
  CatalogChannel,
  CatalogMessage,
  CatalogSignal,
  Command,
  Frame,
  SignalSeries,
  State,
} from "../types";
import { triggerDownload } from "../download";
import {
  SIGNAL_FILTER_SPECS,
} from "../signalFilter";
import { filterActive } from "../filterTree";
import type { FilterNode } from "../filterTree";
import type { SavedFilter } from "../filterLibrary";
import { FilterBar } from "../components/FilterBar";
import {
  MESSAGE_FILTER_SPECS,
} from "../messageFilter";
import { STATS_FILTER_SPECS } from "../statsFilter";
import { Activity } from "../components/Activity";
import { ArmedClearButton } from "../components/ArmedClearButton";
import { BusStatsPanel } from "../components/BusStatsPanel";
import { CursorAnalysis } from "../components/CursorAnalysis";
import { ColumnsMenu } from "../components/ColumnsMenu";
import { DbcExplorer } from "../components/DbcExplorer";
import { EmptyState } from "../components/EmptyState";
import { CopyButton } from "../components/CopyButton";
import { ValuesPanel } from "../components/ValuesPanel";
import { MessageTable } from "../components/MessageTable";
import { PanelFilterInput } from "../components/PanelFilterInput";
import { RateChart } from "../components/RateChart";
import {
  SignalChart,
  cursorLabels,
  type ChartCursor,
  type ChartSignalAction,
  type SignalView,
} from "../components/SignalChart";
import { SpecPanel } from "../components/SpecPanel";
import { SomeIpPanel } from "../components/SomeIpPanel";
import { chartSpanS, MIN_CHART_WINDOW_S } from "../chartWindow";
import type { ChartYMode } from "../chartScale";
import { StatePanel } from "../components/StatePanel";
import { StatsTable } from "../components/StatsTable";
import { TraceTable } from "../components/TraceTable";
import type { TraceJump } from "../components/TraceTable";
import {
  DockSlotSurface,
  SlotHeader,
  SlotMaximizeButton,
  SlotMenu,
  type PanelInstanceInfo,
} from "../components/DockSlot";
import { UiIcon } from "../components/icons";
import {
  assignPanel,
  moveSlot,
  panelsFor,
  panelRefKind,
  parsePanelRef,
  type DockState,
} from "../dockLayout";
import { TRACE_FILTER_SPECS } from "../traceFilter";
import type {
  StateRow,
  StateWindow as StateWindowInfo,
  ValueRow,
  ValuesWindow as ValueWindowInfo,
} from "../types";
import {
  type Theme,
} from "../theme";
import {
  addPanelPage,
  addPanelPageFromFile,
  duplicatePanelPage,
  exportPanelFile,
  importPanelFile,
  panelFileName,
  parsePanelHex,
  removePanelPage,
  renamePanelPage,
  selectPanelPage,
  type PanelBook,
  type PanelButton,
  type PanelFrameSend,
} from "../panelPage";

import {
  clock,
  panelMeta,
  type DockDrag,
  type ReferenceRun,
  type ShellMode,
} from "./support";

/// Everything App owns that the extracted panel renderers read.
export interface PanelRenderContext {
  state: State | null;
  emptyWorkspace: JSX.Element;
  theme: "dark" | "light";
  setDock: (value: StateUpdater<DockState>) => void;
  maximizedSlot: number | null;
  setMaximizedSlot: (value: StateUpdater<number | null>) => void;
  dock: DockState;
  setTheme: (value: StateUpdater<Theme>) => void;
  traceEpoch: number;
  traceQueryFor: (window: number) => string;
  traceBusFor: (window: number) => string;
  traceFilterFor: (window: number) => FilterRule | FilterGroup;
  traceColumnsFor: (window: number) => TraceColumnPrefs;
  traceFilterKeyFor: (window: number) => string;
  setTraceQueryFor: (window: number, value: string) => void;
  setTraceBusFor: (window: number, value: string) => void;
  setTraceFilterFor: (window: number, value: FilterNode) => void;
  setTraceColumnsFor: (window: number, value: TraceColumnPrefs) => void;
  traceJump: TraceJump | null;
  setTraceJump: (value: StateUpdater<TraceJump | null>) => void;
  traceRows: Frame[];
  explorerOpen: boolean;
  openExplorer: () => void;
  openExport: (kind: string) => void;
  openReplay: () => void;
  openBuses: () => void;
  canControl: boolean;
  run: (command: Command) => Promise<boolean>;
  showMessageInTrace: (message: Message) => void;
  showInTrace: (query: string, bus?: string) => void;
  filterLibrary: SavedFilter[];
  setFilterLibrary: (value: StateUpdater<SavedFilter[]>) => void;
  traceAtTop: boolean;
  traceNewCount: number;
  traceTopRef: MutableRef<(() => void) | null>;
  placeChartCursor: (tUs: number) => void;
  setChartCursorAt: (slot: "A" | "B", tUs: number) => void;
  addFrameSignals: (
    frame: Frame,
    target: "chart" | "values" | "state",
  ) => Promise<void>;
  addFrameSignal: (
    frame: Frame,
    name: string,
    target: "chart" | "values" | "state",
  ) => Promise<void>;
  goToTimeUs: (tUs: number, explainBehind?: boolean) => void;
  triggerFromTrace: (frame: Frame) => void;
  setTraceAtTop: (value: StateUpdater<boolean>) => void;
  setTraceNewCount: (value: StateUpdater<number>) => void;
  catalog: Catalog | null;
  catalogLoading: boolean;
  catalogError: string;
  activeChartKeys: Set<string>;
  valueKeys: Set<string>;
  addExplorerChart: (channel: CatalogChannel, message: CatalogMessage, signal: CatalogSignal) => void;
  addExplorerValues: (channel: CatalogChannel, message: CatalogMessage, signal: CatalogSignal) => void;
  setExplorerOpen: (value: StateUpdater<boolean>) => void;

  messageQueryFor: (window: number) => string;
  messageBusFor: (window: number) => string;
  messageFilterFor: (window: number) => FilterRule | FilterGroup;
  messageColumnsFor: (window: number) => unknown;
  setMessageQueryFor: (window: number, value: string) => void;
  setMessageBusFor: (window: number, value: string) => void;
  setMessageFilterFor: (window: number, value: FilterNode) => void;
  setMessageColumnsFor: (window: number, value: unknown) => void;
  showToast: (message: string) => void;
  allMessagesExpanded: boolean;
  setAllMessagesExpanded: (value: StateUpdater<boolean>) => void;
  chartPalette: Palette;
  latest: SeriesPoint | undefined;
  signalsQueryFor: (window: number) => string;
  signalsFilterFor: (window: number) => FilterRule | FilterGroup;
  chartSeriesFor: (window: number) => SignalSeries[];
  setSignalsQueryFor: (window: number, value: string) => void;
  setSignalsFilterFor: (window: number, value: FilterNode) => void;
  readSeriesFor: (window: number) => SignalSeries[];
  signalOverlay: boolean;
  setSignalOverlay: (value: StateUpdater<boolean>) => void;
  openReferenceFor: (window: number) => void;
  referenceFor: (window: number) => ReferenceRun | null;
  chartExportRefFor: (window: number) => MutableRef<(() => void) | null>;
  openPicker: (window?: number) => void;
  moveSignal: (window: number, key: string, to: number) => void;
  chartSignalAction: (
    window: number,
    key: string,
    action: ChartSignalAction,
  ) => void;
  triggerFromSignal: (key: string) => void;
  measuring: boolean;
  yModesFor: (window: number) => { [x: string]: ChartYMode };
  setYModeFor: (window: number, key: string, mode: ChartYMode) => void;
  signalRanges: { [x: string]: { min: number; max: number; }; };
  downloadChartCsvFor: (
    window: number,
    fromS: number,
    toS: number,
  ) => void;
  exportRange: { fromUs: number; toUs: number; } | null;
  setExportKind: (value: StateUpdater<string>) => void;
  setExportOpen: (value: StateUpdater<boolean>) => void;
  valuesQuery: string;
  valuesFilter: FilterRule | FilterGroup;
  valuesWindows: ValueWindowInfo[];
  firstValuesId: number;
  valueRowsFor: (window: number) => ValueRow[];
  visibleValueRowsFor: (window: number) => ValueRow[];
  valuesEnabledFor: (window: number) => boolean;
  valuesColumnsFor: (window: number) => number;
  signalsEnabledFor: (window: number) => boolean;
  firstGraphicId: number;
  graphicIds: number[];
  visibleChartSeriesFor: (window: number) => SignalSeries[];
  visibleReadSeriesFor: (window: number) => SignalSeries[];
  cursorSeriesFor: (window: number) => SignalSeries[];
  readRangeFor: (window: number) => { first: number; last: number } | null;
  graphicViewFor: (window: number) => SignalView;
  graphicCursorsFor: (window: number) => ChartCursor[];
  updateGraphicView: (
    window: number,
    update: SignalView | ((old: SignalView) => SignalView),
  ) => void;
  addGraphicCursor: (window: number, t: number) => number;
  moveGraphicCursor: (window: number, id: number, t: number) => void;
  removeGraphicCursor: (window: number, id: number) => void;
  clearGraphicCursors: (window: number) => void;
  traceEnabledFor: (window: number) => boolean;
  messagesEnabledFor: (window: number) => boolean;
  firstTraceId: number;
  firstMessageId: number;
  traceIds: number[];
  messageIds: number[];
  visibleRowsFor: (window: number) => Frame[];
  mainMessagesFor: (window: number) => Message[];
  setValuesQuery: (value: StateUpdater<string>) => void;
  setValuesFilter: (value: StateUpdater<FilterNode>) => void;
  openValuesPicker: (window?: number) => void;
  setValueStyle: (
    value: StateUpdater<{ window: number; row: ValueRow } | null>,
  ) => void;
  removeDerived: (key?: string | undefined) => void;
  stateQuery: string;
  stateFilter: FilterRule | FilterGroup;
  stateWindows: StateWindowInfo[];
  firstStateId: number;
  stateRowsFor: (window: number) => StateRow[];
  visibleStateRowsFor: (window: number) => StateRow[];
  stateWindowSFor: (window: number) => number;
  stateEnabledFor: (window: number) => boolean;
  setStateQuery: (value: StateUpdater<string>) => void;
  setStateFilter: (value: StateUpdater<FilterNode>) => void;
  openStatePicker: (window?: number) => void;
  stateRowRule: (window: number, row: StateRow) => void;
  stateRowRemove: (window: number, row: StateRow) => void;
  lowerStats: StatsRow[];
  panelQuery: string;
  statsFilter: FilterRule | FilterGroup;
  setPanelQuery: (value: StateUpdater<string>) => void;
  setStatsFilter: (value: StateUpdater<FilterNode>) => void;
  statsColumns: unknown;
  setStatsColumns: (value: unknown) => void;
  writeRows: WriteLine[];
  writeKind: string;
  setWriteKind: (value: StateUpdater<string>) => void;
  writeQuery: string;
  setWriteQuery: (value: StateUpdater<string>) => void;
  panelInstances: PanelInstanceInfo[];
  setFocusedSlot: (value: StateUpdater<number>) => void;
  dropCatalogSignal: (event: DragEvent, target: string) => void;
  setDockDrag: (value: StateUpdater<DockDrag>) => void;
  sideRef: { current: HTMLDivElement | null; };
  setShellMode: (value: StateUpdater<ShellMode>) => void;
  setPanelEditing: (value: StateUpdater<boolean>) => void;
  updatePanelBook: (book: PanelBook) => void;
  onPanelImportError: (message: string) => void;
  panelBook: PanelBook;
  activePage: PanelPage;
  setPageConfirmDelete: (value: StateUpdater<string | null>) => void;
  shellMode: "standard" | "panel";
  setPageMenuMode: (value: StateUpdater<"menu" | "move">) => void;
  setPageMenu: (value: StateUpdater<{ id: string; x: number; y: number; } | null>) => void;
  pageRename: { id: string; name: string; } | null;
  setPageRename: (value: StateUpdater<{ id: string; name: string; } | null>) => void;
  pageConfirmDelete: string | null;
}

/// Panel headers, dock shell and Panel-page actions, split out of app.tsx.
/// The context is built by App from its own local state and callbacks.
export function createPanelRenderers(ctx: PanelRenderContext) {
  const {
    state,
    emptyWorkspace,
    theme,
    setDock,
    maximizedSlot,
    setMaximizedSlot,
    dock,
    setTheme,
    traceEpoch,
    traceQueryFor,
    traceBusFor,
    traceFilterFor,
    traceColumnsFor,
    traceFilterKeyFor,
    setTraceQueryFor,
    setTraceBusFor,
    setTraceFilterFor,
    setTraceColumnsFor,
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
    activeChartKeys,
    valueKeys,
    addExplorerChart,
    addExplorerValues,
    setExplorerOpen,
    messageQueryFor,
    messageBusFor,
    messageFilterFor,
    messageColumnsFor,
    setMessageQueryFor,
    setMessageBusFor,
    setMessageFilterFor,
    setMessageColumnsFor,
    showToast,
    allMessagesExpanded,
    setAllMessagesExpanded,
    chartPalette,
    latest,
    signalsQueryFor,
    signalsFilterFor,
    chartSeriesFor,
    setSignalsQueryFor,
    setSignalsFilterFor,
    readSeriesFor,
    signalOverlay,
    setSignalOverlay,
    openReferenceFor,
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
    graphicIds,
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
    traceIds,
    messageIds,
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
    onPanelImportError,
    panelBook,
    activePage,
    setPageConfirmDelete,
    shellMode,
    setPageMenuMode,
    setPageMenu,
    pageRename,
    setPageRename,
    pageConfirmDelete,
  } = ctx;

  const renderRate = () =>
    state && state.buses.length === 0 ? (
      emptyWorkspace
    ) : (state?.series.length ?? 0) === 0 ? (
      trafficEmpty("No rate data yet")
    ) : (
      <RateChart
        points={state?.series ?? []}
        channels={state?.channels ?? []}
        theme={theme}
      />
    );

  const slotPick = (slot: number, panel: string) => {
    setDock((old) => assignPanel(old, slot, panel));
  };

  const slotMove = (slot: number, to: number) => {
    setDock((old) => moveSlot(old, slot, to));
    if (maximizedSlot === slot) setMaximizedSlot(to);
  };

  const toggleSlotMaximize = (slot: number) => {
    setMaximizedSlot((old) => (old === slot ? null : slot));
  };

  const slotMenu = (slot: number, panel: string) => (
    <SlotMenu
      dock={dock}
      slot={slot}
      panel={panel}
      instances={panelInstances}
      onPick={(next) => slotPick(slot, next)}
      onMove={(to) => slotMove(slot, to)}
    />
  );

  const slotMax = (slot: number) => (
    <SlotMaximizeButton
      maximized={maximizedSlot === slot}
      onClick={() => toggleSlotMaximize(slot)}
      theme={theme}
      onTheme={() => setTheme(theme === "dark" ? "light" : "dark")}
    />
  );

  const slotHeader = (
    slot: number,
    panel: string,
    props: {
      leading?: ComponentChildren;
      meta?: ComponentChildren;
      actions?: ComponentChildren;
    },
  ) => (
    <SlotHeader
      dock={dock}
      slot={slot}
      panel={panel}
      instances={panelInstances}
      onPick={(next) => slotPick(slot, next)}
      onMove={(to) => slotMove(slot, to)}
      onMaximize={() => toggleSlotMaximize(slot)}
      maximized={maximizedSlot === slot}
      theme={theme}
      onTheme={() => setTheme(theme === "dark" ? "light" : "dark")}
      {...props}
    />
  );

  const trafficEmpty = (title: string) => (
    <EmptyState
      title={title}
      hint={
        measuring
          ? "Measurement is running; traffic will appear here."
          : "Start a measurement or choose a recording to inspect."
      }
      actions={
        <>
          {!measuring && canControl && (
            <button
              type="button"
              class="mini primary"
              onClick={() => void run({ type: "start" })}
            >
              Start measurement
            </button>
          )}
          <button type="button" class="mini" onClick={openReplay}>
            Browse recordings…
          </button>
        </>
      }
    />
  );

  const addSignalsEmpty = (title: string, onAdd: () => void) => (
    <EmptyState
      title={title}
      hint="Pick a signal to follow its live value."
      actions={
        <button type="button" class="mini primary" onClick={onAdd}>
          Add signals
        </button>
      }
    />
  );

  const renderTracePanel = (slot: number, window: number) => {
    const rows = visibleRowsFor(window);
    const query = traceQueryFor(window);
    const bus = traceBusFor(window);
    const traceFilter = traceFilterFor(window);
    const traceColumns = traceColumnsFor(window);
    const traceFilterKey = traceFilterKeyFor(window);
    return (
    <>
      <TraceTable
        key={`${bus}:${traceEpoch}`}
        rows={rows}
        filterKey={traceFilterKey}
        filtered={Boolean(
          query.trim() ||
            bus !== "all" ||
            filterActive(traceFilter),
        )}
        columns={traceColumns}
        onColumnsChange={(next) => setTraceColumnsFor(window, next)}
        jump={traceJump}
        onJumpDone={() => setTraceJump(null)}
        leading={slotMenu(slot, "trace")}
        meta={panelMeta("frame", rows.length, traceRows.length)}
        actions={
          <>
            <button
              type="button"
              class={`mini icon-btn ${explorerOpen ? "on" : ""}`}
              title="Browse DBC signals and add them to the chart or Values"
              aria-label="DBC signals"
              onClick={openExplorer}
            >
              <UiIcon name="book" />
            </button>
            <button
              type="button"
              class="mini icon-btn"
              onClick={() => openExport("trace")}
              title="Export the trace to an ASC or PCAP host file"
              aria-label="Export trace"
            >
              <UiIcon name="download" />
            </button>
            <ArmedClearButton
              disabled={!canControl || traceRows.length === 0}
              title={
                traceRows.length === 0
                  ? "No frames to clear"
                  : !canControl
                    ? "Clearing needs a running measurement"
                    : "Clear the visible trace; measurement keeps running"
              }
              confirmTitle="Click again to clear the visible trace"
              label="Clear trace"
              confirmLabel="Confirm clear trace"
              onClear={() => void run({ type: "clear_trace" })}
            />
            <ColumnsMenu
              columns={traceColumns}
              onChange={(next) => setTraceColumnsFor(window, next)}
            />
            <select
              value={bus}
              onChange={(e) => {
                setTraceBusFor(window, (e.target as HTMLSelectElement).value);
              }}
            >
              <option value="all">All buses</option>
              {state?.buses.map((entry) => (
                <option key={`${entry.kind}:${entry.index}`} value={entry.name}>
                  {entry.name}
                </option>
              ))}
            </select>
            <FilterBar
              query={query}
              onQuery={(value) => setTraceQueryFor(window, value)}
              filter={traceFilter}
              onFilter={(value) => setTraceFilterFor(window, value)}
              fields={TRACE_FILTER_SPECS}
              label="Filter trace"
              placeholder="Filter id, name, data…"
              scope="trace"
              savedFilters={filterLibrary}
              onSavedFilters={setFilterLibrary}
            />
            <button
              type="button"
              class="mini icon-btn"
              disabled={traceAtTop || traceRows.length === 0}
              title={
                traceNewCount > 0
                  ? `${traceNewCount} new frames · jump to the newest`
                  : "Jump to the newest frames at the top"
              }
              aria-label="Back to top"
              onClick={() => traceTopRef.current?.()}
            >
              <UiIcon name="arrow-up" />
              {traceNewCount > 0 && (
                <span class="mini-count">
                  {traceNewCount > 999 ? "999+" : traceNewCount}
                </span>
              )}
            </button>
          </>
        }
        trailing={slotMax(slot)}
        onQuery={(value) => setTraceQueryFor(window, value)}
        empty={
          !traceEnabledFor(window) ? (
            <div class="pages-empty">
              Disconnected. Reconnect Trace in Layout → Pages → Filters, or
              choose another input filter.
            </div>
          ) : state && state.buses.length === 0 ? (
            emptyWorkspace
          ) : rows.length === 0 &&
            !(
              traceQueryFor(window).trim() ||
              traceBusFor(window) !== "all" ||
              filterActive(traceFilterFor(window))
            ) ? (
            trafficEmpty("No frames yet")
          ) : undefined
        }
        onChartCursor={placeChartCursor}
        onSetChartCursor={setChartCursorAt}
        onAddToChart={(frame) => void addFrameSignals(frame, "chart")}
        onAddToValues={(frame) => void addFrameSignals(frame, "values")}
        onShowTime={(tUs) => goToTimeUs(tUs, false)}
        onTrigger={triggerFromTrace}
        scrollToTopRef={traceTopRef}
        onAtTopChange={setTraceAtTop}
        onNewCountChange={setTraceNewCount}
      />
      {explorerOpen && (
        <DbcExplorer
          catalog={catalog}
          loading={catalogLoading}
          error={catalogError}
          charted={activeChartKeys}
          watched={valueKeys}
          onAddChart={addExplorerChart}
          onAddValues={addExplorerValues}
          onClose={() => setExplorerOpen(false)}
        />
      )}
    </>
  );
  };

  const messageAsFrame = (message: Message): Frame => ({
    kind: message.kind,
    addr: message.addr,
    tUs: 0,
    bus: message.bus,
    busName: message.busName,
    id: message.id,
    extended: message.extended,
    name: message.name,
    dir: "Rx",
    len: message.len,
    data: message.data,
    fd: false,
    brs: false,
  });

  const renderMessagesPanel = (slot: number, window: number) => {
    const messages = mainMessagesFor(window);
    const messageQuery = messageQueryFor(window);
    const messageBus = messageBusFor(window);
    const messageFilter = messageFilterFor(window);
    const messageColumns = messageColumnsFor(window);
    return (
    <>
      {slotHeader(slot, "messages", {
        meta: panelMeta("message", messages.length),
        actions: (
          <>
            <select
              value={messageBus}
              title="Bus filter for this Messages instance"
              onChange={(event) =>
                setMessageBusFor(
                  window,
                  (event.target as HTMLSelectElement).value,
                )
              }
            >
              <option value="all">All buses</option>
              {state?.buses.map((entry) => (
                <option key={`${entry.kind}:${entry.index}`} value={entry.name}>
                  {entry.name}
                </option>
              ))}
            </select>
            <FilterBar
              query={messageQuery}
              onQuery={(value) => setMessageQueryFor(window, value)}
              filter={messageFilter}
              onFilter={(value) => setMessageFilterFor(window, value)}
              fields={MESSAGE_FILTER_SPECS}
              label="Filter messages"
              placeholder="Filter messages…"
              scope="message"
              savedFilters={filterLibrary}
              onSavedFilters={setFilterLibrary}
            />
            <CopyButton
              text={messages
                .map(
                  (message) =>
                    `${message.busName}\t${message.addr || `0x${message.id.toString(16).toUpperCase()}`}\t${message.name}\t${message.cycleMs.toFixed(1)}\t${message.data}`,
                )
                .join("\n")}
              disabled={messages.length === 0}
              title={
                messages.length === 0
                  ? "No visible messages to copy"
                  : "Copy the visible messages as tab-separated rows"
              }
              ariaLabel="Copy messages"
            >
              <UiIcon name="clipboard" />
            </CopyButton>
            <ArmedClearButton
              className="message-clear"
              disabled={messages.length === 0}
              title={
                messages.length === 0
                  ? "No message counters to reset"
                  : "Reset message counters; Trace data is kept"
              }
              confirmTitle="Click again to reset message counters"
              label="Reset message counters"
              confirmLabel="Confirm reset message counters"
              onClear={() => void run({ type: "clear_messages" })}
            />
            <button
              type="button"
              class="mini icon-btn"
              disabled={messages.length === 0}
              title={
                messages.length === 0
                  ? "No visible messages to expand"
                  : allMessagesExpanded
                    ? "Collapse all decoded signal rows"
                    : "Expand all decoded signal rows"
              }
              aria-label={allMessagesExpanded ? "Collapse all" : "Expand all"}
              onClick={() => {
                const next = !allMessagesExpanded;
                setAllMessagesExpanded(next);
                void run({ type: "set_all_messages_expanded", on: next });
              }}
            >
              <UiIcon
                name={allMessagesExpanded ? "chevrons-up" : "chevrons-down"}
              />
            </button>
            <button
              type="button"
              class="mini icon-btn"
              onClick={() => openExport("messages")}
              title="Export messages to a host CSV file"
              aria-label="Export messages"
            >
              <UiIcon name="download" />
            </button>
          </>
        ),
      })}
      <MessageTable
        key={state?.log ?? state?.projectPath ?? "untitled"}
        rows={messagesEnabledFor(window) ? messages : []}
        filtered={messageQuery.trim() !== "" || filterActive(messageFilter)}
        columnWidths={messageColumns}
        onColumnWidthsChange={(next) => setMessageColumnsFor(window, next)}
        empty={
          !messagesEnabledFor(window) ? (
            <div class="pages-empty">
              Disconnected. Reconnect Messages in Layout → Pages → Filters, or
              choose another input filter.
            </div>
          ) : state && state.buses.length === 0 ? (
            emptyWorkspace
          ) : messages.length === 0 &&
            !(
              messageQueryFor(window).trim() ||
              messageBusFor(window) !== "all" ||
              filterActive(messageFilterFor(window))
            ) ? (
            trafficEmpty("No messages yet")
          ) : undefined
        }
        onExpand={(key, on) =>
          void run({ type: "set_message_expanded", key, on })
        }
        onShowInTrace={showMessageInTrace}
        onAddSignals={(message, target) =>
          void addFrameSignals(messageAsFrame(message), target)
        }
        onAddSignal={(message, signal, target) =>
          void addFrameSignal(messageAsFrame(message), signal.name, target)
        }
        onTriggerMessage={(message) =>
          triggerFromTrace(messageAsFrame(message))
        }
      />
    </>
  );
  };

  const renderRatePanel = (slot: number) => (
    <>
      {slotHeader(slot, "rate", {
        actions: (
          <strong class="readout">
            {state ? state.fps.toFixed(0) : "—"} f/s
          </strong>
        ),
      })}
      {(!state || state.buses.length > 0) && (
        <div class="chart-legend">
          <span class="legend-key">
            <i style={{ background: chartPalette.rateTotal }} />
            Total <b>{state ? state.fps.toFixed(0) : "—"}</b> f/s
          </span>
          {state?.channels.map((channel, index) => (
            <span class="legend-key" key={channel.name}>
              <i
                style={{
                  background:
                    chartPalette.buses[index % chartPalette.buses.length],
                }}
              />
              {channel.name}{" "}
              <b>{(latest?.busRates[index] ?? 0).toFixed(0)}</b> f/s
              <em>{(latest?.busLoads[index] ?? 0).toFixed(1)}%</em>
            </span>
          ))}
        </div>
      )}
      {renderRate()}
    </>
  );

  const renderSignalsPanel = (slot: number, window: number) => {
    const cursors = graphicCursorsFor(window);
    const view = graphicViewFor(window);
    const charted = chartSeriesFor(window);
    const readOnly = readSeriesFor(window);
    const chartLanes = visibleChartSeriesFor(window);
    const readLanes = visibleReadSeriesFor(window);
    const cursorLanes = cursorSeriesFor(window);
    const readWindowRange = readRangeFor(window);
    const signalsQuery = signalsQueryFor(window);
    const signalsFilter = signalsFilterFor(window);
    const reference = referenceFor(window);
    const chartYModes = yModesFor(window);
    const labels = cursorLabels(cursors);
    const filtered =
      signalsQuery.trim() !== "" || filterActive(signalsFilter);
    const cursorA =
      labels.indexOf("A") >= 0 ? cursors[labels.indexOf("A")] : undefined;
    const cursorB =
      labels.indexOf("B") >= 0 ? cursors[labels.indexOf("B")] : undefined;
    return (
      <>
        {slotHeader(slot, "signals", {
          meta: filtered
            ? panelMeta("lane", chartLanes.length, charted.length)
            : undefined,
          actions: (
            <>
              <FilterBar
                query={signalsQuery}
                onQuery={(value) => setSignalsQueryFor(window, value)}
                filter={signalsFilter}
                onFilter={(value) => setSignalsFilterFor(window, value)}
                fields={SIGNAL_FILTER_SPECS}
                label="Filter chart signals"
                placeholder="Filter signals…"
                scope="signal"
                savedFilters={filterLibrary}
                onSavedFilters={setFilterLibrary}
              />
              {cursors.length > 0 && (
                <ArmedClearButton
                  title="Remove all time cursors"
                  confirmTitle="Click again to remove all time cursors"
                  label="Clear cursors"
                  confirmLabel="Confirm clear cursors"
                  onClear={() => clearGraphicCursors(window)}
                />
              )}
              {cursorA && cursorB && (
                <span
                  class="meta cursor-delta"
                  title="Time between cursors A and B"
                >
                  Δt {Math.abs(cursorB.t - cursorA.t).toFixed(3)}s
                </span>
              )}
              <button
                type="button"
                class={`mini icon-btn ${signalOverlay ? "on" : ""}`}
                title={
                  signalOverlay
                    ? "Back to one lane per signal"
                    : "Overlay all signals on one normalized plot"
                }
                aria-label="Overlay signals"
                onClick={() => setSignalOverlay((value) => !value)}
              >
                <UiIcon name="layers" />
              </button>
              <button
                type="button"
                class="mini icon-btn"
                disabled={chartLanes.length === 0 && readLanes.length === 0}
                title="Fit the window to the longest plotted time span"
                aria-label="Fit chart window"
                onClick={() => {
                  const span = chartSpanS([
                    ...chartLanes,
                    ...readLanes,
                    ...cursorLanes,
                  ]);
                  const runSpan = state
                    ? (state.runMode === "Replay"
                        ? (state.replayTotalUs ?? 0)
                        : state.simTimeUs) / 1e6
                    : 0;
                  updateGraphicView(window, {
                    windowS: Math.max(MIN_CHART_WINDOW_S, span ?? runSpan),
                    endS: null,
                  });
                }}
              >
                <UiIcon name="fit" />
              </button>
              <button
                type="button"
                class="mini icon-btn"
                title="Overlay an aligned CSV from a previous run"
                aria-label="Reference CSV"
                onClick={() => openReferenceFor(window)}
              >
                <UiIcon name="file" />
              </button>
              {reference && (
                <span
                  class="reference-chip"
                  title={`Reference ${reference.name}; its time + ${reference.offsetS.toFixed(3)} s is matched to the live time`}
                >
                  REF {reference.offsetS >= 0 ? "+" : ""}
                  {reference.offsetS.toFixed(3)}s
                </span>
              )}
              <button
                type="button"
                class="mini icon-btn"
                disabled={charted.length === 0 && readOnly.length === 0}
                title={
                  charted.length === 0 && readOnly.length === 0
                    ? "Select at least one signal to export an image"
                    : "Save the current chart view as a PNG image"
                }
                aria-label="Export chart image"
                onClick={() => chartExportRefFor(window).current?.()}
              >
                <UiIcon name="camera" />
              </button>
              <button
                type="button"
                class="mini icon-btn"
                disabled={charted.length === 0 && readOnly.length === 0}
                title={
                  charted.length === 0 && readOnly.length === 0
                    ? "Select at least one signal to add a cursor"
                    : "Add a time cursor at the middle of the visible data"
                }
                aria-label="Add cursor"
                onClick={() =>
                  addGraphicCursor(
                    window,
                    Math.max(
                      0,
                      (view.endS ?? (state?.simTimeUs ?? 0) / 1e6) -
                        view.windowS / 2,
                    ),
                  )
                }
              >
                <UiIcon name="cursor" />
              </button>
              <button
                type="button"
                class="mini icon-btn"
                title="Choose signals to plot or read at cursors"
                aria-label="Add signals"
                onClick={() => void openPicker(window)}
              >
                <UiIcon name="plus-signal" />
              </button>
            </>
          ),
        })}
        <div class="signal-stack">
          {!signalsEnabledFor(window) ? (
            <div class="values-host">
              <div class="pages-empty">
                Disconnected. Reconnect this page in Layout → Pages → Filters,
                or choose another input filter.
              </div>
            </div>
          ) : state && state.buses.length === 0 ? (
            emptyWorkspace
          ) : (
            <SignalChart
              series={chartLanes}
              markers={state?.markers ?? []}
              theme={theme}
              onReorder={
                filtered ? () => {} : (key, to) => moveSignal(window, key, to)
              }
              view={view}
              onView={(update) => updateGraphicView(window, update)}
              cursors={cursors}
              onAddCursor={(t) => addGraphicCursor(window, t)}
              onMoveCursor={(id, t) => moveGraphicCursor(window, id, t)}
              onRemoveCursor={(id) => removeGraphicCursor(window, id)}
              onClearCursors={() => clearGraphicCursors(window)}
              onSignalAction={(key, action) =>
                chartSignalAction(window, key, action)
              }
              onTriggerSignal={triggerFromSignal}
              fullscreen={maximizedSlot === slot}
              measuring={measuring}
              paused={state?.tracePaused ?? false}
              reference={reference}
              onOpenReference={() => openReferenceFor(window)}
              overlay={signalOverlay}
              onToggleOverlay={() => setSignalOverlay((value) => !value)}
              yModes={chartYModes}
              onYMode={(key, mode) => setYModeFor(window, key, mode)}
              ranges={signalRanges}
              hasReadout={readLanes.length > 0}
              readRange={readWindowRange}
              readCount={readLanes.length}
              filtered={filtered}
              showCursorTools={false}
              exportRef={chartExportRefFor(window)}
            />
          )}
          {maximizedSlot === slot && (
            <CursorAnalysis
              series={cursorLanes}
              cursors={cursors}
              onDownloadRange={(from, to) =>
                downloadChartCsvFor(window, from, to)
              }
              onExportRange={
                exportRange
                  ? () => {
                      setExportKind("signals");
                      setExportOpen(true);
                    }
                  : undefined
              }
            />
          )}
        </div>
      </>
    );
  };
  const renderValuesPanel = (slot: number, window: number) => (
    <>
      {slotHeader(slot, "values", {
        meta:
          valuesQuery.trim() || filterActive(valuesFilter)
            ? panelMeta(
                "row",
                visibleValueRowsFor(window).length,
                valueRowsFor(window).length,
              )
            : undefined,
        actions: (
          <>
            <FilterBar
              query={valuesQuery}
              onQuery={setValuesQuery}
              filter={valuesFilter}
              onFilter={setValuesFilter}
              fields={SIGNAL_FILTER_SPECS}
              label="Filter values signals"
              placeholder="Filter signals…"
              scope="signal"
              savedFilters={filterLibrary}
              onSavedFilters={setFilterLibrary}
            />
            <button
              type="button"
              class="mini"
              title={
                valuesColumnsFor(window) >= 2
                  ? "Switch Values to one column"
                  : "Switch Values to two columns"
              }
              aria-label="Values columns"
              onClick={() =>
                void run({
                  type: "set_values_columns",
                  window,
                  columns: valuesColumnsFor(window) >= 2 ? 1 : 2,
                })
              }
            >
              {valuesColumnsFor(window) >= 2 ? "2 col" : "1 col"}
            </button>
            <button
              type="button"
              class="mini icon-btn"
              title="Choose the signals to watch"
              aria-label="Add signals"
              onClick={() => void openValuesPicker(window)}
            >
              <UiIcon name="plus-signal" />
            </button>
            <ArmedClearButton
              disabled={valueRowsFor(window).length === 0}
              title={
                valueRowsFor(window).length === 0
                  ? "No watched signals to clear"
                  : "Clear watched signals"
              }
              confirmTitle="Click again to clear all watched signals"
              label="Clear watched signals"
              confirmLabel="Confirm clear watched signals"
              onClear={() => void run({ type: "clear_values", window })}
            />
          </>
        ),
      })}
      {!valuesEnabledFor(window) && (
        <div class="values-host">
          <div class="pages-empty">
            Disconnected. Reconnect this page in Layout → Pages → Filters, or
            choose another input filter.
          </div>
        </div>
      )}
      {valuesEnabledFor(window) && <ValuesPanel
        rows={visibleValueRowsFor(window)}
        filtered={valuesQuery.trim() !== "" || filterActive(valuesFilter)}
        empty={
          state && state.buses.length === 0
            ? emptyWorkspace
            : visibleValueRowsFor(window).length === 0 &&
                valuesQuery.trim() === "" &&
                !filterActive(valuesFilter)
              ? addSignalsEmpty("No signals yet", () =>
                  openValuesPicker(window),
                )
              : undefined
        }
        columns={valuesColumnsFor(window)}
        theme={theme}
        onMoveRow={(key, to) =>
          void run({ type: "move_value_row", window, key, to })
        }
        onConfigure={(row) => setValueStyle({ window, row })}
        onBar={(row, bar) =>
          void run({
            type: "configure_value",
            window,
            key: row.key,
            bar,
          })
        }
        onRemove={(row) =>
          row.kind === "derived"
            ? removeDerived(row.frame)
            : void run({
                type: "remove_value",
                window,
                kind: row.kind,
                ch: row.ch,
                id: row.id,
                ext: row.ext,
                frame: row.frame,
                name: row.name,
              })
        }
      />}
    </>
  );

  const renderStatePanel = (slot: number, window: number) => (
    <>
      {slotHeader(slot, "state", {
        meta:
          stateQuery.trim() || filterActive(stateFilter)
            ? panelMeta(
                "row",
                visibleStateRowsFor(window).length,
                stateRowsFor(window).length,
              )
            : undefined,
        actions: (
          <>
            <FilterBar
              query={stateQuery}
              onQuery={setStateQuery}
              filter={stateFilter}
              onFilter={setStateFilter}
              fields={SIGNAL_FILTER_SPECS}
              label="Filter state signals"
              placeholder="Filter signals…"
              scope="signal"
              savedFilters={filterLibrary}
              onSavedFilters={setFilterLibrary}
            />
            <button
              type="button"
              class="mini icon-btn"
              title="Choose the signals to show as bands"
              aria-label="Add signals"
              onClick={() => void openStatePicker(window)}
            >
              <UiIcon name="plus-signal" />
            </button>
            <ArmedClearButton
              disabled={stateRowsFor(window).length === 0}
              title={
                stateRowsFor(window).length === 0
                  ? "No state bands to clear"
                  : "Clear state bands"
              }
              confirmTitle="Click again to clear all state bands"
              label="Clear state bands"
              confirmLabel="Confirm clear state bands"
              onClear={() => void run({ type: "clear_state", window })}
            />
          </>
        ),
      })}
      {!stateEnabledFor(window) && (
        <div class="values-host">
          <div class="pages-empty">
            Disconnected. Reconnect this page in Layout → Pages → Filters, or
            choose another input filter.
          </div>
        </div>
      )}
      {stateEnabledFor(window) && <StatePanel
        rows={visibleStateRowsFor(window)}
        filtered={stateQuery.trim() !== "" || filterActive(stateFilter)}
        empty={
          state && state.buses.length === 0
            ? emptyWorkspace
            : visibleStateRowsFor(window).length === 0 &&
                stateQuery.trim() === "" &&
                !filterActive(stateFilter)
              ? addSignalsEmpty("No signals yet", () =>
                  openStatePicker(window),
                )
              : undefined
        }
        windowS={stateWindowSFor(window)}
        theme={theme}
        onWindow={(seconds) =>
          void run({ type: "set_state_window", window, seconds })
        }
        onRule={(row) => stateRowRule(window, row)}
        onRemove={(row) => stateRowRemove(window, row)}
      />}
    </>
  );

  const renderStatisticsPanel = (slot: number) => (
    <>
      {slotHeader(slot, "statistics", {
        meta: panelMeta(
          "row",
          lowerStats.length,
          panelQuery.trim() || filterActive(statsFilter)
            ? state?.stats.length ?? 0
            : undefined,
        ),
        actions: (
          <>
            <FilterBar
              query={panelQuery}
              onQuery={setPanelQuery}
              filter={statsFilter}
              onFilter={setStatsFilter}
              fields={STATS_FILTER_SPECS}
              label="Filter message statistics"
              placeholder="Filter stats…"
              scope="stats"
              savedFilters={filterLibrary}
              onSavedFilters={setFilterLibrary}
            />
            <button
              type="button"
              class="mini icon-btn lower-export"
              onClick={() => openExport("stats")}
              title="Export this panel to a host file"
              aria-label="Export statistics"
            >
              <UiIcon name="download" />
            </button>
          </>
        ),
      })}
      <div class="panel-list">
        <StatsTable
          rows={lowerStats}
          filtered={panelQuery.trim() !== "" || filterActive(statsFilter)}
          empty={state && state.buses.length === 0 ? emptyWorkspace : undefined}
          columnWidths={statsColumns}
          onColumnWidthsChange={setStatsColumns}
        />
      </div>
    </>
  );

  const renderBusPanel = (slot: number) => (
    <>
      {slotHeader(slot, "bus", {
        meta: panelMeta("bus", state?.busStats.length ?? 0, undefined, "buses"),
      })}
      <BusStatsPanel
        buses={state?.busStats ?? []}
        theme={theme}
        empty={
          state && state.buses.length === 0
            ? emptyWorkspace
            : (state?.busStats.length ?? 0) === 0
              ? trafficEmpty("No bus load data yet")
              : undefined
        }
      />
    </>
  );

  const renderSpecPanel = (slot: number) => (
    <>
      {slotHeader(slot, "spec", {
        meta: panelMeta("violation", state?.specRows.length ?? 0),
      })}
      <SpecPanel
        rows={state && state.buses.length > 0 ? state.specRows : []}
        tolerance={state?.specTolerance ?? 5}
        grace={state?.specGrace ?? 3}
        periodic={state?.specPeriodic ?? 0}
        onTolerance={(value) =>
          void run({ type: "set_spec_tolerance", value })
        }
        onGrace={(value) => void run({ type: "set_spec_grace", value })}
        onClear={() => void run({ type: "clear_spec" })}
        onExport={() => openExport("spec")}
        empty={
          state && state.buses.length === 0
            ? emptyWorkspace
            : !measuring && !state?.log
              ? trafficEmpty("No specification data yet")
              : undefined
        }
      />
    </>
  );

  const renderSomeIpPanel = (slot: number) => (
    <>
      {slotHeader(slot, "someip", {
        meta: panelMeta("message", state?.someip?.length ?? 0),
      })}
      <SomeIpPanel
        rows={state?.someip ?? []}
        services={state?.someipServices ?? []}
        subscriptions={state?.someipSubscriptions ?? []}
        issues={state?.someipIssues ?? []}
        empty={state && state.buses.length === 0 ? emptyWorkspace : undefined}
        onBrowse={openReplay}
        onBuses={openBuses}
      />
    </>
  );

  const renderWritePanel = (slot: number) => (
    <>
      {slotHeader(slot, "write", {
        meta: panelMeta("line", writeRows.length),
        actions: (
          <button
            type="button"
            class="mini icon-btn lower-export"
            onClick={() => openExport("write")}
            title="Export this panel to a host file"
            aria-label="Export log"
          >
            <UiIcon name="download" />
          </button>
        ),
      })}
      {state && state.buses.length === 0 ? (
        emptyWorkspace
      ) : (
        <div class="panel-list">
          <div class="panel-filter-row">
          <select
            value={writeKind}
            onChange={(event) =>
              setWriteKind((event.target as HTMLSelectElement).value)
            }
          >
            <option value="all">All lines</option>
            <option value="script">Script</option>
            <option value="info">Info</option>
            <option value="warn">Warn</option>
            <option value="error">Error</option>
          </select>
          <PanelFilterInput
            value={writeQuery}
            placeholder="Filter text…"
            label="Filter log text"
            onInput={setWriteQuery}
          />
        </div>
        <Activity
          rows={writeRows}
          clock={clock}
          filtered={writeKind !== "all" || writeQuery.trim() !== ""}
          onFind={(query) => showInTrace(query)}
        />
        </div>
      )}
    </>
  );

  const renderDockPanel = (panel: string, slot: number) => {
    const ref = parsePanelRef(panel);
    const kind = ref?.kind ?? panelRefKind(panel);
    const valuesWindow =
      ref?.window && valuesWindows.some((entry) => entry.id === ref.window)
        ? ref.window
        : firstValuesId;
    const stateWindow =
      ref?.window && stateWindows.some((entry) => entry.id === ref.window)
        ? ref.window
        : firstStateId;
    const graphicWindow =
      ref?.window && graphicIds.includes(ref.window)
        ? ref.window
        : firstGraphicId;
    const traceWindow =
      ref?.window && traceIds.includes(ref.window)
        ? ref.window
        : firstTraceId;
    const messageWindow =
      ref?.window && messageIds.includes(ref.window)
        ? ref.window
        : firstMessageId;
    switch (kind) {
      case "trace":
        return renderTracePanel(slot, traceWindow);
      case "messages":
        return renderMessagesPanel(slot, messageWindow);
      case "rate":
        return renderRatePanel(slot);
      case "signals":
        return renderSignalsPanel(slot, graphicWindow);
      case "values":
        return renderValuesPanel(slot, valuesWindow);
      case "state":
        return renderStatePanel(slot, stateWindow);
      case "statistics":
        return renderStatisticsPanel(slot);
      case "bus":
        return renderBusPanel(slot);
      case "spec":
        return renderSpecPanel(slot);
      case "someip":
        return renderSomeIpPanel(slot);
      case "write":
        return renderWritePanel(slot);
      default:
        return renderMessagesPanel(slot, messageWindow);
    }
  };

  const renderSlot = (slot: number, style?: JSX.CSSProperties) => {
    const panel = panelsFor(dock)[slot] ?? "messages";
    const kind = panelRefKind(panel);
    const acceptsDrop = kind === "signals" || kind === "values";
    return (
      <DockSlotSurface
        panel={panel}
        slot={slot}
        maximized={maximizedSlot === slot}
        style={style}
        dock={dock}
        instances={panelInstances}
        onPick={(next) => slotPick(slot, next)}
        onMove={(to) => slotMove(slot, to)}
        onFocus={() => setFocusedSlot(slot)}
        onDragOver={
          acceptsDrop
            ? (event) => {
                if (
                  event.dataTransfer?.types.includes(
                    "application/x-roxy-signal",
                  )
                ) {
                  event.preventDefault();
                }
              }
            : undefined
        }
        onDrop={
          acceptsDrop ? (event) => dropCatalogSignal(event, kind) : undefined
        }
      >
        {renderDockPanel(panel, slot)}
      </DockSlotSurface>
    );
  };

  const renderDock = () => {
    const ratio = dock.ratios[dock.layout];
    if (dock.layout === "focus") {
      return <div class="dock-body focus">{renderSlot(0)}</div>;
    }
    if (dock.layout === "split") {
      return (
        <div class="dock-body split">
          {renderSlot(0, { flex: `${ratio.x} 1 0` })}
          <div
            class="splitter vertical dock-splitter"
            title="Drag to resize the pages"
            onPointerDown={(event) => {
              event.preventDefault();
              setDockDrag("x");
            }}
          />
          {renderSlot(1, { flex: `${1 - ratio.x} 1 0` })}
        </div>
      );
    }
    if (dock.layout === "main-side") {
      return (
        <div class="dock-body main-side">
          {renderSlot(0, { flex: `${ratio.x} 1 0` })}
          <div
            class="splitter vertical dock-splitter"
            title="Drag to resize the main page and the side column"
            onPointerDown={(event) => {
              event.preventDefault();
              setDockDrag("x");
            }}
          />
          <div
            class="dock-side"
            ref={sideRef}
            style={{ flex: `${1 - ratio.x} 1 0` }}
          >
            {renderSlot(1, { flex: `${ratio.y} 1 0` })}
            <div
              class="splitter horizontal dock-splitter"
              title="Drag to resize the two side pages"
              onPointerDown={(event) => {
                event.preventDefault();
                setDockDrag("y");
              }}
            />
            {renderSlot(2, { flex: `${1 - ratio.y} 1 0` })}
          </div>
        </div>
      );
    }
    return (
      <div
        class="dock-body quad"
        style={{
          gridTemplateColumns: `${ratio.x}fr 3px ${1 - ratio.x}fr`,
          gridTemplateRows: `${ratio.y}fr 3px ${1 - ratio.y}fr`,
        }}
      >
        {renderSlot(0, { gridColumn: "1", gridRow: "1" })}
        {renderSlot(1, { gridColumn: "3", gridRow: "1" })}
        <div
          class="splitter vertical dock-splitter quad-v"
          title="Drag to resize the two columns"
          onPointerDown={(event) => {
            event.preventDefault();
            setDockDrag("x");
          }}
        />
        <div
          class="splitter horizontal dock-splitter quad-h"
          title="Drag to resize the two rows"
          onPointerDown={(event) => {
            event.preventDefault();
            setDockDrag("y");
          }}
        />
        {renderSlot(2, { gridColumn: "1", gridRow: "3" })}
        {renderSlot(3, { gridColumn: "3", gridRow: "3" })}
      </div>
    );
  };

  const showStandard = () => {
    setShellMode("standard");
    setPanelEditing(false);
    setMaximizedSlot(null);
  };

  const showPanelPage = (id: string) => {
    updatePanelBook(selectPanelPage(panelBook, id));
    setShellMode("panel");
    setMaximizedSlot(null);
    setExplorerOpen(false);
  };

  const newPanelPage = () => {
    const added = addPanelPage(panelBook);
    updatePanelBook(added.book);
    setShellMode("panel");
    setPanelEditing(true);
    setMaximizedSlot(null);
    setExplorerOpen(false);
  };

  const openPageMenuAt = (id: string, x: number, y: number) => {
    if (shellMode !== "panel" || activePage.id !== id) showPanelPage(id);
    setPageConfirmDelete(null);
    setPageMenuMode("menu");
    setPageMenu({
      id,
      x: Math.max(8, Math.min(x, window.innerWidth - 230)),
      y: Math.max(8, Math.min(y, window.innerHeight - 260)),
    });
  };

  const openPageMenu = (event: MouseEvent, id: string) => {
    event.preventDefault();
    openPageMenuAt(id, event.clientX, event.clientY);
  };

  const commitPageRename = () => {
    if (!pageRename) return;
    updatePanelBook(renamePanelPage(panelBook, pageRename.id, pageRename.name));
    setPageRename(null);
  };

  const duplicatePage = (id: string) => {
    const copy = duplicatePanelPage(panelBook, id);
    if (!copy) {
      showToast("Cannot duplicate this page");
      return;
    }
    updatePanelBook(copy.book);
    setShellMode("panel");
    setPanelEditing(true);
    setPageMenu(null);
  };

  const exportPage = (id: string) => {
    const page = panelBook.pages.find((entry) => entry.id === id);
    if (!page) return;
    const name = panelFileName(page.name);
    const blob = new Blob([exportPanelFile(page)], {
      type: "application/json",
    });
    const url = URL.createObjectURL(blob);
    triggerDownload(url, name);
    window.setTimeout(() => URL.revokeObjectURL(url), 1_000);
    setPageMenu(null);
    showToast(`Exported ${name}`);
  };

  const importPanelPage = async (file: File) => {
    let raw: unknown;
    try {
      raw = JSON.parse(await file.text());
    } catch {
      const message = "That Panel file is not valid JSON";
      onPanelImportError(message);
      showToast(message);
      return;
    }
    const result = importPanelFile(raw);
    if ("error" in result) {
      onPanelImportError(result.error);
      showToast(result.error);
      return;
    }
    onPanelImportError("");
    const added = addPanelPageFromFile(panelBook, result.page);
    updatePanelBook(added.book);
    setShellMode("panel");
    setPanelEditing(true);
    showToast(`Imported ${added.page.name}`);
  };

  const deletePage = (id: string) => {
    const page = panelBook.pages.find((entry) => entry.id === id);
    if (!page) return;
    if (page.widgets.length > 0 && pageConfirmDelete !== id) {
      setPageConfirmDelete(id);
      return;
    }
    updatePanelBook(removePanelPage(panelBook, id));
    setPageMenu(null);
    setPageConfirmDelete(null);
  };

  // The physical mode ships chosen signal values; the core encodes them and
  // keeps the database's start value for everything else.
  const panelPhysical = (frame: PanelFrameSend) => {
    if (frame.mode !== "physical") return {};
    const signals: Record<string, number> = {};
    for (const entry of frame.values ?? []) signals[entry.name] = entry.value;
    return { physical: true, signals };
  };

  const runPanelAction = (widget: PanelButton): string | null => {
    if (widget.action === "send") {
      const frame = widget.frame;
      const data = frame ? parsePanelHex(frame.data) : null;
      if (!frame || data === null) {
        return "This button has no valid message";
      }
      if (frame.protocol === "can") {
        void run({
          type: "panel_send_frame",
          channel: frame.channel,
          id: frame.id,
          extended: frame.extended,
          data,
          ...panelPhysical(frame),
        });
      } else if (frame.protocol === "fr") {
        void run({
          type: "panel_send_fr_frame",
          bus: frame.bus,
          slot: frame.slot,
          data,
          ...panelPhysical(frame),
        });
      } else if (frame.protocol === "someip") {
        void run({
          type: "panel_send_someip",
          bus: frame.bus,
          service: frame.service,
          method: frame.method,
          client: frame.client,
          session: frame.session,
          message_type: frame.messageType,
          data,
          transport: frame.transport ?? "udp",
          host: frame.host ?? "127.0.0.1",
          port: frame.port ?? 30490,
          values: frame.mode === "physical" && frame.values?.length
            ? Object.fromEntries(
                frame.values
                  .filter((entry) => entry.text === undefined)
                  .map((entry) => [entry.name, entry.value]),
              )
            : undefined,
          texts: frame.mode === "physical" && frame.values?.length
            ? Object.fromEntries(
                frame.values
                  .filter((entry) => entry.text !== undefined)
                  .map((entry) => [entry.name, entry.text ?? ""]),
              )
            : undefined,
        });
      } else {
        void run({
          type: "panel_send_eth_frame",
          bus: frame.bus,
          frame: frame.frame,
          data,
          ...panelPhysical(frame),
        });
      }
      return null;
    }
    if (widget.action === "script") {
      const name = widget.script?.trim() ?? "";
      if (!name) {
        return "This button has no script action";
      }
      void run({ type: "run_panel_action", name, value: widget.argument });
      return null;
    }
    return "This button has no action";
  };

  return {
    renderRate,
    slotMenu,
    slotHeader,
    renderTracePanel,
    renderMessagesPanel,
    renderRatePanel,
    renderSignalsPanel,
    renderValuesPanel,
    renderStatePanel,
    renderStatisticsPanel,
    renderBusPanel,
    renderSpecPanel,
    renderSomeIpPanel,
    renderWritePanel,
    renderDockPanel,
    renderSlot,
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
  };
}
