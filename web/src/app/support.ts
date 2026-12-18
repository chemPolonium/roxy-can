//! Pure helpers shared by the App shell: saved-view normalization, local
//! storage access, small formatters and the UI-FPS hook.

import { useEffect, useState } from "preact/hooks";
import { MAX_CHART_WINDOW_S, MIN_CHART_WINDOW_S } from "../chartWindow";
import type { MeasurementFilter, SignalSeries } from "../types";
import { normalizeFilter } from "../filterTree";
import type {
  FilterFieldSpec,
  FilterGroup,
  FilterNode,
} from "../filterTree";
import {
  normalizeFilterLibrary,
  type SavedFilter,
} from "../filterLibrary";
import { SIGNAL_FILTER_SPECS } from "../signalFilter";
import { MESSAGE_FILTER_SPECS } from "../messageFilter";
import { STATS_FILTER_SPECS } from "../statsFilter";
import { TRACE_FILTER_SPECS } from "../traceFilter";
import { normalizeDock, type DockState } from "../dockLayout";
import type { ChartCursor, SignalView } from "../components/SignalChart";
import type { ChartYMode } from "../chartScale";
import type { ReferenceColumns, ReferenceData } from "../components/ReferenceModal";

export type ShellMode = "standard" | "panel";
export type DockDrag = "x" | "y" | null;

export const LAYOUT_KEY = "roxy-can-web.layout";
export const VIEW_KEY = "roxy-can-web.view";
/// Per-browser preference for the shared signal-history memory budget.
export const HISTORY_BUDGET_KEY = "roxy-can-web.history-budget";
export const TRACE_CAP = 50_000;
/// Display-point budget per signal. The time span is preserved by thinning
/// min/max buckets, not by dropping the oldest points.
export const SIGNAL_CAP = 72_000;
/// Every plotted signal shares this display budget. The backend seeds the
/// same way; the browser applies it again while appending live deltas so a
/// page left open all day cannot grow one array per lane without limit.
export const SIGNAL_POINT_BUDGET = 1_048_576;
export const SIGNAL_MIN_CAP = 256;

/// Per-lane cap for a selection of `selected` signals.
export function signalDisplayCap(selected: number): number {
  const lanes = Math.max(1, selected);
  return Math.max(
    SIGNAL_MIN_CAP,
    Math.min(SIGNAL_CAP, Math.floor(SIGNAL_POINT_BUDGET / lanes)),
  );
}

/// Thins a signal series to the display budget while keeping its first and
/// last timestamps. Each bucket contributes its min and max in time order,
/// so spikes survive the way CANoe's Pixel mode keeps pixel-edge min/max.
export function thinSignalPoints(
  points: [number, number][],
  cap = SIGNAL_CAP,
): [number, number][] {
  const thinAt = cap + Math.floor(cap / 8);
  if (points.length <= thinAt) return points;
  const buckets = Math.max(1, Math.floor(cap / 2));
  const per = Math.ceil(points.length / buckets);
  const out: [number, number][] = [];
  for (let i = 0; i < points.length; i += per) {
    const chunk = points.slice(i, i + per);
    let min = chunk[0];
    let max = chunk[0];
    for (const p of chunk) {
      if (p[1] < min[1]) min = p;
      if (p[1] > max[1]) max = p;
    }
    if (min[0] <= max[0]) {
      out.push(min);
      if (max[0] !== min[0]) out.push(max);
    } else {
      out.push(max);
      out.push(min);
    }
  }
  const last = points[points.length - 1];
  if (out.length === 0 || out[out.length - 1][0] !== last[0]) out.push(last);
  return out.length > cap ? out.slice(-cap) : out;
}

/// Appends a live delta to a lane's display history. Below the thinning
/// threshold the existing buffer is extended in place so a long measurement
/// does not copy tens of thousands of points on every poll; once it crosses
/// the threshold the min/max thinning allocates a fresh array.
export function appendSignalPoints(
  previous: [number, number][] | undefined,
  added: [number, number][],
  cap = SIGNAL_CAP,
): [number, number][] {
  if (!previous) return added;
  if (added.length === 0) return previous;
  const thinAt = cap + Math.floor(cap / 8);
  if (previous.length + added.length <= thinAt) {
    for (const point of added) previous.push(point);
    return previous;
  }
  return thinSignalPoints([...previous, ...added], cap);
}

/// App-wide shortcuts stay out of typing fields and overlays. The script
/// editor and dialogs then own their own keymaps (F9 breakpoint, Ctrl+S file).
export function globalShortcutsBlocked(
  target: Pick<HTMLElement, "tagName" | "isContentEditable"> | null,
  overlayOpen: boolean,
): boolean {
  if (overlayOpen) return true;
  if (!target) return false;
  return (
    target.isContentEditable ||
    target.tagName === "INPUT" ||
    target.tagName === "TEXTAREA" ||
    target.tagName === "SELECT"
  );
}

interface LegacyView {
  mainView?: unknown;
  tab?: unknown;
  chartTab?: unknown;
  chartTab2?: unknown;
  chartSplit?: unknown;
  splitRatio?: unknown;
  layout?: unknown;
}

interface ViewFilters {
  values: FilterGroup;
  /// Legacy Data/Monitor filters, read only for old workspaces.
  monitor?: FilterGroup;
  data?: FilterGroup;
  message: FilterGroup;
  trace: FilterGroup;
  signals: FilterGroup;
  state: FilterGroup;
  stats: FilterGroup;
}

export interface TraceViewState {
  query: string;
  bus: string;
  filter: FilterNode;
  columns: unknown;
}

export interface MessageViewState {
  query: string;
  bus: string;
  filter: FilterNode;
  columns: unknown;
}

export interface SignalViewState {
  query: string;
  filter: FilterNode;
}

export interface GraphicSeriesSelection {
  /// Signal keys drawn as lanes, in lane order.
  chart: string[];
  /// Signal keys read at cursors without a lane.
  read: string[];
}

export interface SavedView {
  shellMode: ShellMode;
  dock: DockState;
  overlay: boolean;
  signalView: SignalView;
  yModes?: Record<string, ChartYMode>;
  derivedReads?: { id: string; name: string }[];
  cursors: ChartCursor[];
  filters?: ViewFilters;
  filterLibrary?: SavedFilter[];
  measurementFilters?: MeasurementFilter[];
  recorderFilters?: Record<string, string>;
  /// Window module input filter: `values:1` / `state:2` -> filter id.
  windowFilters?: Record<string, string>;
  /// Window module disconnected state; absent means connected.
  windowEnabled?: Record<string, boolean>;
  traceInstances?: { id: number; name: string }[];
  messageInstances?: { id: number; name: string }[];
  graphicInstances?: { id: number; name: string }[];
  /// Extra Trace/Messages instances own their search, bus, filter and columns;
  /// the first instance keeps using the top-level fields.
  extraTraceViews?: Record<number, TraceViewState>;
  extraMessageViews?: Record<number, MessageViewState>;
  /// Extra Graphic instances own their search, filter and Y modes.
  extraSignalViews?: Record<number, SignalViewState>;
  extraGraphicYModes?: Record<number, Record<string, ChartYMode>>;
  /// Extra Graphic instances own their window and cursors; the first instance
  /// keeps using the top-level `signalView` / `cursors`.
  graphicViews?: Record<number, SignalView>;
  graphicCursors?: Record<number, ChartCursor[]>;
  /// Per-instance signal selection: the filter decides what may arrive,
  /// this list decides what a Graphic actually plots or reads.
  graphicSeries?: Record<number, GraphicSeriesSelection>;
}

export interface SavedWorkspace extends Partial<SavedView>, LegacyView {
  traceColumns?: unknown;
  messageColumns?: unknown;
  statsColumns?: unknown;
  readSignals?: unknown;
}

export function normalizeView(
  saved: SavedWorkspace,
  legacyLayout?: unknown,
): Partial<SavedView> {
  const raw: SavedWorkspace =
    saved && typeof saved === "object" ? saved : {};
  const docking = normalizeDock(raw.dock, {
    mainView: raw.mainView,
    tab: raw.tab,
    chartTab: raw.chartTab,
    layout: raw.layout ?? legacyLayout,
  });
  const windowS = clamp(
    Number(raw.signalView?.windowS) || 30,
    MIN_CHART_WINDOW_S,
    MAX_CHART_WINDOW_S,
  );
  const rawEnd = raw.signalView?.endS;
  const endS =
    typeof rawEnd === "number" && Number.isFinite(rawEnd) ? rawEnd : null;
  const cursors: ChartCursor[] = [];
  if (Array.isArray(raw.cursors)) {
    for (const cursor of raw.cursors.slice(0, 16)) {
      if (!Number.isFinite(cursor?.id) || !Number.isFinite(cursor?.t)) continue;
      const label =
        cursor.label === "A" || cursor.label === "B" ? cursor.label : undefined;
      cursors.push({
        id: cursor.id,
        t: cursor.t,
        ...(label ? { label } : {}),
      });
    }
  }
  const yModes: Record<string, ChartYMode> = {};
  if (raw.yModes && typeof raw.yModes === "object") {
    for (const [key, mode] of Object.entries(raw.yModes).slice(0, 256)) {
      if (mode === "auto" || mode === "memory" || mode === "dbc") {
        yModes[key] = mode;
      }
    }
  }
  const derivedReads: { id: string; name: string }[] = [];
  if (Array.isArray(raw.derivedReads)) {
    for (const entry of raw.derivedReads.slice(0, 64)) {
      if (
        entry &&
        typeof entry.id === "string" &&
        entry.id &&
        typeof entry.name === "string" &&
        entry.name
      ) {
        derivedReads.push({ id: entry.id, name: entry.name });
      }
    }
  }
  const shellMode: ShellMode =
    raw.shellMode === "panel" || raw.shellMode === "standard"
      ? raw.shellMode
      : raw.mainView === "panel"
        ? "panel"
        : "standard";
  const hasFilters = !!raw.filters && typeof raw.filters === "object";
  const rawFilters = hasFilters
    ? (raw.filters as unknown as Record<string, unknown>)
    : {};
  const filters: ViewFilters = {
    // Old workspaces had separate Monitor and Data filters; Values takes the
    // Data filter when present, otherwise the Monitor filter.
    values: normalizeFilter(
      rawFilters.values ?? rawFilters.data ?? rawFilters.monitor,
      SIGNAL_FILTER_SPECS,
    ),
    message: normalizeFilter(rawFilters.message, MESSAGE_FILTER_SPECS),
    trace: normalizeFilter(rawFilters.trace, TRACE_FILTER_SPECS),
    signals: normalizeFilter(rawFilters.signals, SIGNAL_FILTER_SPECS),
    state: normalizeFilter(rawFilters.state, SIGNAL_FILTER_SPECS),
    stats: normalizeFilter(rawFilters.stats, STATS_FILTER_SPECS),
  };
  const measurementFilters: MeasurementFilter[] = [];
  if (Array.isArray(raw.measurementFilters)) {
    for (const entry of raw.measurementFilters.slice(0, 64)) {
      if (
        entry &&
        typeof entry.id === "string" &&
        entry.id &&
        typeof entry.name === "string" &&
        typeof entry.text === "string"
      ) {
        measurementFilters.push({
          id: entry.id,
          name: entry.name || entry.id,
          text: entry.text,
          enabled: entry.enabled !== false,
        });
      }
    }
  }
  const recorderFilters: Record<string, string> = {};
  if (raw.recorderFilters && typeof raw.recorderFilters === "object") {
    for (const [id, filter] of Object.entries(raw.recorderFilters).slice(
      0,
      64,
    )) {
      if (typeof filter === "string" && filter) recorderFilters[id] = filter;
    }
  }
  const windowFilters: Record<string, string> = {};
  if (raw.windowFilters && typeof raw.windowFilters === "object") {
    for (const [key, filter] of Object.entries(raw.windowFilters).slice(0, 64)) {
      if (typeof filter === "string" && filter) windowFilters[key] = filter;
    }
  }
  const windowEnabled: Record<string, boolean> = {};
  if (raw.windowEnabled && typeof raw.windowEnabled === "object") {
    for (const [key, enabled] of Object.entries(raw.windowEnabled).slice(0, 64)) {
      if (typeof enabled === "boolean") windowEnabled[key] = enabled;
    }
  }
  const parseInstances = (value: unknown): { id: number; name: string }[] => {
    if (!Array.isArray(value)) return [];
    const out: { id: number; name: string }[] = [];
    const seen = new Set<number>();
    for (const entry of value.slice(0, 16)) {
      if (!entry || typeof entry.id !== "number" || !Number.isInteger(entry.id)) {
        continue;
      }
      if (entry.id <= 0 || seen.has(entry.id)) continue;
      seen.add(entry.id);
      out.push({
        id: entry.id,
        name:
          typeof entry.name === "string" && entry.name
            ? entry.name
            : `Page ${entry.id}`,
      });
    }
    return out;
  };
  const traceInstances = parseInstances(raw.traceInstances);
  const messageInstances = parseInstances(raw.messageInstances);
  const parseWindowViews = (
    value: unknown,
    fields: FilterFieldSpec[],
  ): Record<number, TraceViewState> => {
    const views: Record<number, TraceViewState> = {};
    if (!value || typeof value !== "object") return views;
    for (const [key, raw] of Object.entries(
      value as Record<string, unknown>,
    ).slice(0, 16)) {
      const id = Number(key);
      if (!Number.isInteger(id) || id <= 0) continue;
      const source =
        raw && typeof raw === "object"
          ? (raw as Record<string, unknown>)
          : {};
      views[id] = {
        query:
          typeof source.query === "string" ? source.query.slice(0, 200) : "",
        bus: typeof source.bus === "string" ? source.bus : "all",
        filter: normalizeFilter(source.filter, fields),
        columns: source.columns,
      };
    }
    return views;
  };
  const extraTraceViews = parseWindowViews(
    raw.extraTraceViews,
    TRACE_FILTER_SPECS,
  );
  const extraMessageViews = parseWindowViews(
    raw.extraMessageViews,
    MESSAGE_FILTER_SPECS,
  );
  const extraSignalViews: Record<number, SignalViewState> = {};
  if (raw.extraSignalViews && typeof raw.extraSignalViews === "object") {
    for (const [key, value] of Object.entries(
      raw.extraSignalViews as Record<string, unknown>,
    ).slice(0, 16)) {
      const id = Number(key);
      if (!Number.isInteger(id) || id <= 0) continue;
      const source =
        value && typeof value === "object"
          ? (value as Record<string, unknown>)
          : {};
      extraSignalViews[id] = {
        query:
          typeof source.query === "string" ? source.query.slice(0, 200) : "",
        filter: normalizeFilter(source.filter, SIGNAL_FILTER_SPECS),
      };
    }
  }
  const extraGraphicYModes: Record<number, Record<string, ChartYMode>> = {};
  if (raw.extraGraphicYModes && typeof raw.extraGraphicYModes === "object") {
    for (const [key, value] of Object.entries(
      raw.extraGraphicYModes as Record<string, unknown>,
    ).slice(0, 16)) {
      const id = Number(key);
      if (!Number.isInteger(id) || id <= 0) continue;
      if (!value || typeof value !== "object") continue;
      const modes: Record<string, ChartYMode> = {};
      for (const [signal, mode] of Object.entries(
        value as Record<string, unknown>,
      ).slice(0, 256)) {
        if (mode === "auto" || mode === "memory" || mode === "dbc") {
          modes[signal] = mode;
        }
      }
      extraGraphicYModes[id] = modes;
    }
  }
  const graphicInstances = parseInstances(raw.graphicInstances);
  const graphicViews: Record<number, SignalView> = {};
  if (raw.graphicViews && typeof raw.graphicViews === "object") {
    for (const [key, value] of Object.entries(
      raw.graphicViews as Record<string, unknown>,
    ).slice(0, 16)) {
      const id = Number(key);
      if (!Number.isInteger(id) || id <= 0) continue;
      const source =
        value && typeof value === "object"
          ? (value as Record<string, unknown>)
          : {};
      const windowS = clamp(
    Number(source.windowS) || 30,
    MIN_CHART_WINDOW_S,
    MAX_CHART_WINDOW_S,
  );
      const rawEnd = source.endS;
      const endS =
        typeof rawEnd === "number" && Number.isFinite(rawEnd) ? rawEnd : null;
      graphicViews[id] = { windowS, endS };
    }
  }
  const parseSeriesKeys = (value: unknown): string[] => {
    if (!Array.isArray(value)) return [];
    const keys: string[] = [];
    const seen = new Set<string>();
    for (const key of value.slice(0, 64)) {
      if (
        typeof key !== "string" ||
        !key ||
        key.length > 200 ||
        seen.has(key)
      ) {
        continue;
      }
      seen.add(key);
      keys.push(key);
    }
    return keys;
  };
  const graphicSeries: Record<number, GraphicSeriesSelection> = {};
  if (raw.graphicSeries && typeof raw.graphicSeries === "object") {
    for (const [key, value] of Object.entries(
      raw.graphicSeries as Record<string, unknown>,
    ).slice(0, 16)) {
      const id = Number(key);
      if (!Number.isInteger(id) || id <= 0) continue;
      const source =
        value && typeof value === "object"
          ? (value as Record<string, unknown>)
          : {};
      const chart = parseSeriesKeys(source.chart);
      const chartSet = new Set(chart);
      const read = parseSeriesKeys(source.read).filter(
        (item) => !chartSet.has(item),
      );
      if (chart.length > 0 || read.length > 0) {
        graphicSeries[id] = { chart, read };
      }
    }
  }
  const graphicCursors: Record<number, ChartCursor[]> = {};
  if (raw.graphicCursors && typeof raw.graphicCursors === "object") {
    for (const [key, value] of Object.entries(
      raw.graphicCursors as Record<string, unknown>,
    ).slice(0, 16)) {
      const id = Number(key);
      if (!Number.isInteger(id) || id <= 0 || !Array.isArray(value)) continue;
      const list: ChartCursor[] = [];
      for (const cursor of value.slice(0, 16)) {
        if (!Number.isFinite(cursor?.id) || !Number.isFinite(cursor?.t)) {
          continue;
        }
        const label =
          cursor.label === "A" || cursor.label === "B" ? cursor.label : undefined;
        list.push({
          id: cursor.id,
          t: cursor.t,
          ...(label ? { label } : {}),
        });
      }
      if (list.length > 0) graphicCursors[id] = list;
    }
  }
  const hasLibrary = Array.isArray(raw.filterLibrary);
  const filterLibrary = normalizeFilterLibrary(raw.filterLibrary);
  return {
    shellMode,
    dock: docking,
    overlay: typeof raw.overlay === "boolean" ? raw.overlay : false,
    yModes,
    derivedReads,
    signalView: { windowS, endS },
    cursors,
    ...(hasFilters ? { filters } : {}),
    ...(hasLibrary ? { filterLibrary } : {}),
    ...(measurementFilters.length > 0 ? { measurementFilters } : {}),
    ...(Object.keys(recorderFilters).length > 0 ? { recorderFilters } : {}),
    ...(Object.keys(windowFilters).length > 0 ? { windowFilters } : {}),
    ...(Object.keys(windowEnabled).length > 0 ? { windowEnabled } : {}),
    ...(traceInstances.length > 0 ? { traceInstances } : {}),
    ...(messageInstances.length > 0 ? { messageInstances } : {}),
    ...(Object.keys(extraTraceViews).length > 0 ? { extraTraceViews } : {}),
    ...(Object.keys(extraMessageViews).length > 0
      ? { extraMessageViews }
      : {}),
    ...(Object.keys(extraSignalViews).length > 0 ? { extraSignalViews } : {}),
    ...(Object.keys(extraGraphicYModes).length > 0
      ? { extraGraphicYModes }
      : {}),
    ...(graphicInstances.length > 0 ? { graphicInstances } : {}),
    ...(Object.keys(graphicViews).length > 0 ? { graphicViews } : {}),
    ...(Object.keys(graphicCursors).length > 0 ? { graphicCursors } : {}),
    ...(Object.keys(graphicSeries).length > 0 ? { graphicSeries } : {}),
  };
}

function loadLegacyLayout(): unknown {
  try {
    const raw = localStorage.getItem(LAYOUT_KEY);
    return raw ? JSON.parse(raw) : undefined;
  } catch {
    return undefined;
  }
}

export function loadView(): Partial<SavedView> {
  try {
    const raw = localStorage.getItem(VIEW_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as SavedWorkspace;
    return normalizeView(parsed, parsed.layout ?? loadLegacyLayout());
  } catch {
    return {};
  }
}

export interface ReferenceRun extends ReferenceData {
  series: Record<string, [number, number][]>;
}

/// Aligned-CSV headers are `bus:signal`; match them to the live lanes, with
/// a unique-name fallback when the bus labels differ.
export function mapReferenceColumns(
  columns: ReferenceColumns,
  series: SignalSeries[],
): Record<string, [number, number][]> {
  const byKey: Record<string, [number, number][]> = {};
  for (const signal of series) {
    let points = columns[`${signal.bus}:${signal.name}`];
    if (!points) {
      const matches = Object.keys(columns).filter(
        (label) => label.slice(label.lastIndexOf(":") + 1) === signal.name,
      );
      if (matches.length === 1) points = columns[matches[0]];
    }
    if (points && points.length > 0) byKey[signal.key] = points;
  }
  return byKey;
}

export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function seconds(us: number, digits = 3): string {
  return (us / 1e6).toFixed(digits);
}

/// One count format for every panel header: `N noun` or `N / M noun`.
export function panelMeta(
  noun: string,
  count: number,
  total?: number,
  plural = `${noun}s`,
): string {
  const shown = count.toLocaleString();
  if (total === undefined) {
    return `${shown} ${count === 1 ? noun : plural}`;
  }
  return `${shown} / ${total.toLocaleString()} ${plural}`;
}

export function useUiFps(): number {
  const [fps, setFps] = useState(0);
  useEffect(() => {
    let frames = 0;
    let last = performance.now();
    let raf = 0;
    const tick = (now: number) => {
      frames += 1;
      if (now - last >= 500) {
        setFps(Math.round((frames * 1000) / (now - last)));
        frames = 0;
        last = now;
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(raf);
  }, []);
  return fps;
}

export function baseName(path: string): string {
  const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return cut >= 0 ? path.slice(cut + 1) : path;
}

export function shortDateTime(ms: number): string {
  if (!ms) return "—";
  const d = new Date(ms);
  const p = (value: number) => String(value).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

export function shortSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${bytes} B`;
}

const RECENT_PROJECTS_KEY = "roxy-can-web.recentProjects";

export function loadLocalRecentProjects(): string[] {
  try {
    const raw = localStorage.getItem(RECENT_PROJECTS_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    return Array.isArray(parsed)
      ? parsed
          .filter((path): path is string => typeof path === "string")
          .slice(0, 8)
      : [];
  } catch {
    return [];
  }
}

export function saveLocalRecentProjects(paths: string[]): void {
  try {
    localStorage.setItem(RECENT_PROJECTS_KEY, JSON.stringify(paths));
  } catch {
    // Private mode can reject storage; the session still works.
  }
}

export function fileNameOf(path: string): string {
  const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return cut >= 0 ? path.slice(cut + 1) : path;
}

export function handleMenuKey(
  event: KeyboardEvent,
  panel: HTMLElement | null,
  close: () => void,
  trigger: HTMLElement | null,
): void {
  if (!panel) return;
  const items = [
    ...panel.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"),
  ];
  if (items.length === 0) return;
  const active = document.activeElement;
  const index = items.indexOf(active as HTMLButtonElement);
  switch (event.key) {
    case "ArrowDown":
      event.preventDefault();
      items[index < 0 ? 0 : (index + 1) % items.length].focus();
      break;
    case "ArrowUp":
      event.preventDefault();
      items[
        index < 0 ? items.length - 1 : (index - 1 + items.length) % items.length
      ].focus();
      break;
    case "Home":
      event.preventDefault();
      items[0].focus();
      break;
    case "End":
      event.preventDefault();
      items[items.length - 1].focus();
      break;
    case "Escape":
      event.preventDefault();
      close();
      trigger?.focus();
      break;
  }
}

export function clock(wallUs: number): string {
  const total = wallUs / 1e6;
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = Math.floor(total % 60);
  const ms = Math.floor((wallUs % 1e6) / 1000);
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}.${String(ms).padStart(3, "0")}`;
}
