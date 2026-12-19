import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import type { SignalSeries } from "../types";
import { fetchSignalRange } from "../api";
import {
  chartYRange,
  extendYMemory,
  type ChartYMode,
  type YMemory,
} from "../chartScale";
import { MAX_CHART_WINDOW_S, MIN_CHART_WINDOW_S } from "../chartWindow";
import { palette, type Theme } from "../theme";
import { triggerDownload } from "../download";
import { ContextMenu } from "./ContextMenu";

const GUTTER = 108;
const AXIS_H = 18;
/// A thin status strip above the lanes keeps LIVE/HOLD off the curves.
const TOP = 14;
/// Right margin holding the per-lane value ticks; overlay has no value axis.
const Y_AXIS_W = 52;
/// Points requested per lane for a visible-range query. Four per screen
/// pixel is already more than the renderer draws.
const RANGE_POINTS = 4_000;

/// A split pane keeps its width: only reserve the axis margin when the lanes
/// are tall enough to carry readable labels.
function yAxisWidth(height: number, lanes: number, overlay: boolean): number {
  if (overlay) return 8;
  const laneH = Math.max(1, (height - TOP - AXIS_H) / Math.max(1, lanes));
  return laneH >= 32 ? Y_AXIS_W : 8;
}

function plotWidthFor(
  width: number,
  height: number,
  lanes: number,
  overlay: boolean,
): number {
  return Math.max(1, width - GUTTER - yAxisWidth(height, lanes, overlay));
}

export interface SignalView {
  windowS: number;
  /// null = follow the newest sample; a number freezes a historical window.
  endS: number | null;
}

export interface ChartCursor {
  id: number;
  t: number;
  /// Trace's Set cursor A/B owns these labels; extra chart cursors take the
  /// next free letter.
  label?: "A" | "B";
}

export type ChartSignalAction = "values" | "state" | "remove";

export interface ReferenceOverlay {
  name: string;
  offsetS: number;
  series: Record<string, [number, number][]>;
}

export function cursorLabels(cursors: ChartCursor[]): string[] {
  const used = new Set<string>();
  for (const cursor of cursors) {
    if (cursor.label) used.add(cursor.label);
  }
  let next = 0;
  return cursors.map((cursor) => {
    if (cursor.label) return cursor.label;
    let label = "";
    do {
      label = String.fromCharCode(65 + (next++ % 26));
    } while (used.has(label));
    used.add(label);
    return label;
  });
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function bounds(series: SignalSeries[]): { first: number; last: number } {
  let first = Number.POSITIVE_INFINITY;
  let last = 0;
  for (const signal of series) {
    if (signal.points.length === 0) continue;
    first = Math.min(first, signal.points[0][0]);
    last = Math.max(last, signal.points[signal.points.length - 1][0]);
  }
  return { first: Number.isFinite(first) ? first : 0, last };
}

/// Index of the first point whose time is >= target.
function lowerBound(points: [number, number][], target: number): number {
  let lo = 0;
  let hi = points.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (points[mid][0] < target) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/// Signal value at a cursor time: the latest sample at or before it, matching
/// what the bus actually carried. The line between samples is only a visual
/// join; it must not invent values the signal never had.
export function sampleAt(
  points: [number, number][],
  target: number,
): number | null {
  if (points.length === 0) return null;
  const index = lowerBound(points, target);
  if (index === 0) return points[0][1];
  if (index >= points.length) return points[points.length - 1][1];
  const [t1, v1] = points[index];
  if (t1 === target) return v1;
  return points[index - 1][1];
}

interface MinMaxBin {
  t0: number;
  min: number;
  max: number;
  last: number;
}

interface BinCache {
  step: number;
  firstT: number;
  lastT: number;
  bins: MinMaxBin[];
}

const BIN_STEPS = [
  0.001, 0.002, 0.004, 0.008, 0.016, 0.032, 0.064, 0.128, 0.25, 0.5, 1, 2, 4,
  8, 16, 32, 64,
];

/// A stable absolute-time bucket grid: the same sample belongs to the same
/// bucket no matter where the LIVE window currently starts.
function pickBinStep(windowS: number, plotW: number): number {
  const target = windowS / Math.max(1, plotW);
  let step = BIN_STEPS[0];
  for (const candidate of BIN_STEPS) {
    if (candidate > target) break;
    step = candidate;
  }
  return step;
}

function addBinPoint(
  bins: MinMaxBin[],
  step: number,
  t: number,
  value: number,
): void {
  const t0 = Math.floor(t / step) * step;
  const tail = bins[bins.length - 1];
  if (tail && tail.t0 === t0) {
    if (value < tail.min) tail.min = value;
    if (value > tail.max) tail.max = value;
    tail.last = value;
    return;
  }
  bins.push({ t0, min: value, max: value, last: value });
}

export /// First bucket whose end is past `time`. Buckets are sorted by their start.
function firstBinEndingAfter(
  bins: MinMaxBin[],
  step: number,
  time: number,
): number {
  let lo = 0;
  let hi = bins.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (bins[mid].t0 + step <= time) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

// Exported alongside updateBins for the cache regression test.
export function rebuildBins(points: [number, number][], step: number): BinCache {
  const bins: MinMaxBin[] = [];
  for (const [t, value] of points) addBinPoint(bins, step, t, value);
  return {
    step,
    firstT: points[0][0],
    lastT: points[points.length - 1][0],
    bins,
  };
}

/// Appends only the samples that arrived since the last draw and drops bins
/// whose points have left the ring. Rebuilds from scratch on a reset or a
/// zoom step change.
export function updateBins(
  cache: BinCache,
  points: [number, number][],
  step: number,
): BinCache {
  const firstT = points[0][0];
  const lastT = points[points.length - 1][0];
  if (
    cache.step !== step ||
    lastT < cache.lastT ||
    firstT < cache.firstT - 1e-9 ||
    cache.bins.length === 0
  ) {
    return rebuildBins(points, step);
  }

  // Drop the expired prefix in one splice instead of shifting every bucket.
  const drop = firstBinEndingAfter(cache.bins, step, firstT);
  if (drop > 0) cache.bins.splice(0, drop);
  // The head bin may still contain samples that were trimmed from the ring.
  if (cache.bins.length && cache.bins[0].t0 < firstT) {
    const t0 = cache.bins[0].t0;
    const from = lowerBound(points, t0);
    const to = lowerBound(points, t0 + step);
    if (from >= to) {
      cache.bins.shift();
    } else {
      let min = Number.POSITIVE_INFINITY;
      let max = Number.NEGATIVE_INFINITY;
      let last = points[from][1];
      for (let i = from; i < to; i++) {
        const value = points[i][1];
        if (value < min) min = value;
        if (value > max) max = value;
        last = value;
      }
      cache.bins[0].min = min;
      cache.bins[0].max = max;
      cache.bins[0].last = last;
    }
  }

  const start = lowerBound(points, cache.lastT + 1e-9);
  for (let i = start; i < points.length; i += 1) {
    addBinPoint(cache.bins, step, points[i][0], points[i][1]);
  }
  cache.firstT = firstT;
  cache.lastT = lastT;
  return cache;
}

function visibleBinRange(
  bins: MinMaxBin[],
  step: number,
  start: number,
  end: number,
): [number, number] {
  const from = firstBinEndingAfter(bins, step, start);
  let lo = from;
  let hi = bins.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (bins[mid].t0 > end) hi = mid;
    else lo = mid + 1;
  }
  return [from, lo];
}

function valueText(value: number): string {
  if (!Number.isFinite(value)) return "—";
  if (Math.abs(value) >= 1000) return value.toFixed(0);
  return value.toFixed(Math.abs(value) >= 100 ? 0 : 1);
}

/// Value-axis ticks must stay inside the right margin, so large magnitudes
/// switch to a compact suffix instead of widening the axis.
function axisText(value: number): string {
  const abs = Math.abs(value);
  if (abs >= 1e9) return `${(value / 1e9).toFixed(1)}G`;
  if (abs >= 1e6) return `${(value / 1e6).toFixed(1)}M`;
  if (abs >= 1e4) return `${(value / 1e3).toFixed(1)}k`;
  return valueText(value);
}

/// Absolute measurement-time labels for the shared chart axis. The right edge
/// is the newest visible sample, not zero, and the tick spacing decides the
/// precision so a 100 ms zoom still separates neighbouring labels.
export function timeAxisText(seconds: number, windowS: number): string {
  const step = Math.abs(windowS) / 4;
  const digits = step >= 10 ? 0 : step >= 1 ? 1 : step >= 0.1 ? 2 : 3;
  const nearZero = Math.abs(seconds) < 0.5 * 10 ** -digits;
  return `${(nearZero ? 0 : seconds).toFixed(digits)}s`;
}

/// Round ticks to 1/2/2.5/5 steps so a live auto range produces stable,
/// readable labels instead of the raw padded extremes. `plotH` filters out
/// steps whose labels would sit closer than the lane can comfortably show.
export function niceTicks(
  low: number,
  high: number,
  maxTicks: number,
  plotH = Number.POSITIVE_INFINITY,
): number[] {
  const span = high - low;
  if (!(span > 0) || !Number.isFinite(span)) return [];
  const rough = span / Math.max(1, maxTicks - 1);
  const base = 10 ** Math.floor(Math.log10(rough));
  const minGap = Number.isFinite(plotH)
    ? Math.max(14, plotH / (maxTicks + 1))
    : 0;
  let best: number[] = [];
  let bestScore = Number.POSITIVE_INFINITY;
  let spaced: number[] = [];
  let spacedScore = Number.POSITIVE_INFINITY;
  for (const mult of [1, 2, 2.5, 5, 10]) {
    const step = base * mult;
    const first = Math.ceil(low / step - 1e-9) * step;
    const ticks: number[] = [];
    for (let v = first; v <= high + step * 1e-9; v += step) {
      ticks.push(Number(v.toFixed(10)));
      if (ticks.length > maxTicks + 2) break;
    }
    if (ticks.length < 2) continue;
    // Overshooting the label budget overlaps the lane; undershooting merely
    // shows fewer ticks, so treat the former as the worse outcome.
    const score =
      ticks.length > maxTicks
        ? 100 + ticks.length - maxTicks
        : maxTicks - ticks.length;
    if (score < bestScore) {
      best = ticks;
      bestScore = score;
    }
    if (minGap > 0 && (step / span) * plotH < minGap) continue;
    if (score < spacedScore) {
      spaced = ticks;
      spacedScore = score;
    }
  }
  if (spaced.length >= 2) return spaced;
  return best.length >= 2 ? best : [low, high];
}

export interface NiceAxis {
  low: number;
  high: number;
  ticks: number[];
}

/// Snap the axis bounds to the tick grid so the labels span the whole lane
/// instead of clustering in the middle. Rejected when the snap would waste
/// too much of the lane or pack the labels; the caller then keeps the padded
/// range with interior ticks.
export function niceAxis(
  low: number,
  high: number,
  maxTicks: number,
  plotH: number,
): NiceAxis | null {
  const span = high - low;
  if (!(span > 0) || !Number.isFinite(span)) return null;
  const target = Math.max(1, maxTicks - 1);
  const rough = span / target;
  const base = 10 ** Math.floor(Math.log10(rough));
  let best: NiceAxis | null = null;
  let bestScore = Number.POSITIVE_INFINITY;
  for (const mult of [1, 2, 2.5, 5, 10]) {
    const step = base * mult;
    const lowB = Math.floor(low / step) * step;
    const highB = Math.ceil(high / step) * step;
    const intervals = Math.round((highB - lowB) / step);
    const count = intervals + 1;
    if (intervals < 1 || count > maxTicks) continue;
    if (plotH / intervals < 20) continue;
    const fill = span / (highB - lowB);
    if (fill < 0.6) continue;
    const ticks: number[] = [];
    for (let i = 0; i <= intervals; i += 1) {
      ticks.push(Number((lowB + i * step).toFixed(10)));
    }
    const score = (maxTicks - count) * 2 + (1 - fill) * 10;
    if (score < bestScore) {
      best = { low: lowB, high: highB, ticks };
      bestScore = score;
    }
  }
  return best;
}

/// Shorten a label to fit the gutter; the full name still shows on hover.
export function fitText(
  ctx: CanvasRenderingContext2D,
  text: string,
  maxWidth: number,
): string {
  if (ctx.measureText(text).width <= maxWidth) return text;
  let cut = text.length;
  while (cut > 0 && ctx.measureText(`${text.slice(0, cut)}…`).width > maxWidth) {
    cut -= 1;
  }
  return cut > 0 ? `${text.slice(0, cut)}…` : "…";
}

/// Middle of the covered range, nudged in small steps until it clears every
/// existing cursor. Returns null when the range is empty or every slot is
/// taken (a cursor is never dropped exactly on top of another one).
export function freeCursorTime(
  from: number,
  to: number,
  existing: number[],
  tolerance: number,
): number | null {
  if (!(to > from)) return null;
  const step = Math.max(tolerance * 2, (to - from) * 0.05);
  const center = (from + to) / 2;
  for (const k of [0, 1, -1, 2, -2, 3, -3, 4, -4]) {
    const t = Math.min(to, Math.max(from, center + k * step));
    if (!existing.some((e) => Math.abs(e - t) <= tolerance)) return t;
  }
  return null;
}

/// Nearest sample time across the plotted series, if it is within tolerance.
export function nearestSampleTime(
  lists: [number, number][][],
  t: number,
  tolerance: number,
): number | null {
  let best: number | null = null;
  let bestDistance = tolerance;
  for (const points of lists) {
    if (points.length === 0) continue;
    const index = lowerBound(points, t);
    if (index < points.length) {
      const distance = Math.abs(points[index][0] - t);
      if (distance <= bestDistance) {
        bestDistance = distance;
        best = points[index][0];
      }
    }
    if (index > 0) {
      const distance = Math.abs(points[index - 1][0] - t);
      if (distance < bestDistance) {
        bestDistance = distance;
        best = points[index - 1][0];
      }
    }
  }
  return best;
}

/// First sample strictly after `t` across the plotted series.
export function nextSampleTime(
  lists: [number, number][][],
  t: number,
): number | null {
  let best = Number.POSITIVE_INFINITY;
  for (const points of lists) {
    const index = lowerBound(points, t + 1e-9);
    if (index < points.length && points[index][0] < best) {
      best = points[index][0];
    }
  }
  return Number.isFinite(best) ? best : null;
}

/// Last sample strictly before `t` across the plotted series.
export function prevSampleTime(
  lists: [number, number][][],
  t: number,
): number | null {
  let best = Number.NEGATIVE_INFINITY;
  for (const points of lists) {
    const index = lowerBound(points, t);
    if (index > 0 && points[index - 1][0] > best) {
      best = points[index - 1][0];
    }
  }
  return Number.isFinite(best) ? best : null;
}

/// Stacked signal lanes on one canvas. Curves are min/max decimated to the
/// pixel columns, so a 12k-point series costs one vertical span per column
/// instead of one line segment per sample.
export function SignalChart({
  series: liveSeries,
  markers = [],
  theme,
  onReorder,
  view,
  onView,
  cursors,
  onAddCursor,
  onMoveCursor,
  onRemoveCursor,
  onClearCursors,
  onSignalAction,
  onTriggerSignal,
  fullscreen,
  measuring,
  paused,
  reference = null,
  onOpenReference,
  overlay = false,
  onToggleOverlay,
  showCursorTools = true,
  hasReadout = false,
  readRange = null,
  readCount = 0,
  filtered = false,
  yModes,
  onYMode,
  ranges,
  exportRef,
}: {
  series: SignalSeries[];
  markers?: number[];
  theme: Theme;
  onReorder: (key: string, to: number) => void;
  view: SignalView;
  onView: (update: (old: SignalView) => SignalView) => void;
  cursors: ChartCursor[];
  onAddCursor: (t: number) => number;
  onMoveCursor: (id: number, t: number) => void;
  onRemoveCursor: (id: number) => void;
  onClearCursors: () => void;
  onSignalAction: (key: string, action: ChartSignalAction) => void;
  /// Arms a trigger watched at this signal's threshold.
  onTriggerSignal?: (key: string) => void;
  fullscreen: boolean;
  measuring: boolean;
  paused: boolean;
  reference?: ReferenceOverlay | null;
  onOpenReference?: () => void;
  overlay?: boolean;
  onToggleOverlay?: () => void;
  showCursorTools?: boolean;
  /// Read-only signals exist: keep a cursor usable on an otherwise empty
  /// chart and follow their newest sample.
  hasReadout?: boolean;
  readRange?: { first: number; last: number } | null;
  readCount?: number;
  /// True when a quick search or advanced filter hides every lane.
  filtered?: boolean;
  /// Value-axis policy per signal; missing entries are Auto. Overlay stays
  /// normalized.
  yModes?: Record<string, ChartYMode>;
  onYMode?: (key: string, mode: ChartYMode) => void;
  /// Declared communication ranges by series key, for the DBC mode.
  ranges?: Record<string, { min: number; max: number }>;
  /// Receives the "save the current view as a PNG" callback so the page
  /// header can trigger it without reaching into the canvas.
  exportRef?: { current: (() => void) | null };
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const dragRef = useRef<{ x: number; endS: number } | null>(null);
  const reorderRef = useRef<{ key: string; from: number; to: number } | null>(
    null,
  );
  const [reorder, setReorder] = useState<{ from: number; to: number } | null>(
    null,
  );
  const [hoverCursorId, setHoverCursorId] = useState<number | null>(null);
  const [activeCursorId, setActiveCursorId] = useState<number | null>(null);
  const [nameTip, setNameTip] = useState<{
    x: number;
    y: number;
    text: string;
  } | null>(null);
  const [overlayHidden, setOverlayHidden] = useState<Set<string>>(new Set());
  const [laneMenu, setLaneMenu] = useState<{
    x: number;
    y: number;
    index: number;
  } | null>(null);
  const [cursorMenu, setCursorMenu] = useState<{
    x: number;
    y: number;
    id: number;
  } | null>(null);
  const cursorDragRef = useRef<number | null>(null);
  const binCacheRef = useRef(new Map<string, BinCache>());
  const yMemoryRef = useRef(new Map<string, YMemory>());
  const yMemorySeenRef = useRef(
    new Map<string, { points: [number, number][]; length: number }>(),
  );
  const rememberYRange = (
    key: string,
    points: [number, number][],
  ): YMemory | undefined => {
    const current = yMemoryRef.current.get(key);
    const seen = yMemorySeenRef.current.get(key);
    // Live deltas append in place; only fold the tail in that common case.
    // A replaced array (range query or thinning) folds from the start.
    const from =
      current && seen && seen.points === points && points.length >= seen.length
        ? seen.length
        : 0;
    const memory = extendYMemory(current, points, from);
    if (memory) yMemoryRef.current.set(key, memory);
    yMemorySeenRef.current.set(key, { points, length: points.length });
    return memory;
  };
  const truncatedRef = useRef(new Set<string>());
  const liveBounds =
    liveSeries.length > 0
      ? bounds(liveSeries)
      : (readRange ?? bounds(liveSeries));
  const keysSig = liveSeries.map((signal) => signal.key).join("|");
  const wantEnd = view.endS ?? liveBounds.last;
  const wantFrom = Math.max(0, wantEnd - view.windowS);
  const [range, setRange] = useState<{
    keys: string;
    from: number;
    to: number;
    byKey: Record<string, [number, number][]>;
  } | null>(null);
  const rangeRef = useRef({
    keys: liveSeries.map((signal) => signal.key),
    keysSig,
    from: wantFrom,
    to: wantEnd,
    hold: view.endS !== null,
  });
  rangeRef.current = {
    keys: liveSeries.map((signal) => signal.key),
    keysSig,
    from: wantFrom,
    to: wantEnd,
    hold: view.endS !== null,
  };
  const rangeRequest = useRef(0);
  // Ask the core only when a visible range can be denser than the global
  // display series. A long window is already best served by the thinned
  // global copy; a short zoom is where the range query restores detail.
  const lanePoints = liveSeries.reduce(
    (n, signal) => Math.max(n, signal.points.length),
    0,
  );
  const liveSpan = Math.max(1, liveBounds.last - liveBounds.first);
  const rangeWanted =
    view.windowS <= MAX_CHART_WINDOW_S &&
    RANGE_POINTS / view.windowS > (lanePoints / liveSpan) * 1.5;

  // A wide window's global series is thinned; zooming must get detail back
  // from the core. HOLD asks once per view change, LIVE refreshes the recent
  // window and the merge below appends the newest live points.
  useEffect(() => {
    if (!rangeWanted) {
      setRange(null);
      return;
    }
    let cancelled = false;
    let timer: number | undefined;
    let inFlight = false;
    let controller: AbortController | null = null;
    const load = async () => {
      if (inFlight) return;
      const { keys, keysSig, from, to } = rangeRef.current;
      if (keys.length === 0 || to <= from) {
        setRange(null);
        return;
      }
      inFlight = true;
      const current = new AbortController();
      controller = current;
      const id = rangeRequest.current + 1;
      rangeRequest.current = id;
      try {
        const byKey = await fetchSignalRange(
          keys,
          from,
          to,
          RANGE_POINTS,
          current.signal,
        );
        if (!cancelled && rangeRequest.current === id) {
          setRange({ keys: keysSig, from, to, byKey });
        }
      } catch {
        if (!current.signal.aborted && !cancelled && rangeRequest.current === id) {
          setRange(null);
        }
      } finally {
        inFlight = false;
      }
    };
    void load();
    if (view.endS === null && measuring && !paused) {
      timer = window.setInterval(() => {
        void load();
      }, 500);
    }
    return () => {
      cancelled = true;
      controller?.abort();
      if (timer !== undefined) window.clearInterval(timer);
    };
  }, [keysSig, view.windowS, view.endS, rangeWanted, measuring, paused]);

  /// Draw the queried range when it covers the view; in LIVE, append the live
  /// samples newer than the query so the right edge still follows the bus.
  const series = useMemo(() => {
    if (!range || range.keys !== keysSig) return liveSeries;
    if (view.endS !== null && Math.abs(range.to - wantEnd) > 1e-6) {
      return liveSeries;
    }
    if (range.from > wantFrom + 1e-6 || range.to < wantFrom) return liveSeries;
    const anyPoints = liveSeries.some(
      (signal) => (range.byKey[signal.key]?.length ?? 0) > 0,
    );
    if (!anyPoints) return liveSeries;
    return liveSeries.map((signal) => {
      const points = range.byKey[signal.key];
      if (!points) return signal;
      if (points.length === 0) {
        // The core range can be empty because the lane is not subscribed in
        // this snapshot (a stale key) or because the visible window has no
        // samples. If the global series still has points inside the view,
        // keep those instead of blanking the lane.
        const from = lowerBound(signal.points, wantFrom);
        const to = lowerBound(signal.points, wantEnd);
        if (to > from) {
          return { ...signal, points: signal.points.slice(from, to) };
        }
        return { ...signal, points };
      }
      if (view.endS !== null) return { ...signal, points };
      const last = points.length > 0 ? points[points.length - 1][0] : -Infinity;
      let lo = 0;
      let hi = signal.points.length;
      while (lo < hi) {
        const mid = (lo + hi) >> 1;
        if (signal.points[mid][0] <= last) lo = mid + 1;
        else hi = mid;
      }
      const tail = lo < signal.points.length ? signal.points.slice(lo) : [];
      return { ...signal, points: tail.length ? [...points, ...tail] : points };
    });
  }, [liveSeries, range, keysSig, view.endS, wantFrom, wantEnd]);
  const timeBounds = liveBounds;
  const liveEnd = view.endS ?? timeBounds.last;

  /// Hands the page header a one-click "save this view as a PNG". The
  /// canvas is transparent, so the export composites it over the theme's
  /// page background; cursors, lane names and the LIVE tag are already
  /// painted on the canvas itself.
  useEffect(() => {
    if (!exportRef) return;
    exportRef.current = () => {
      const canvas = canvasRef.current;
      if (!canvas || canvas.width === 0 || canvas.height === 0) return;
      const out = document.createElement("canvas");
      out.width = canvas.width;
      out.height = canvas.height;
      const ctx = out.getContext("2d");
      if (!ctx) return;
      const styles = window.getComputedStyle(document.documentElement);
      ctx.fillStyle = styles.getPropertyValue("--bg").trim() || "#0a0c10";
      ctx.fillRect(0, 0, out.width, out.height);
      ctx.drawImage(canvas, 0, 0);
      out.toBlob((blob) => {
        if (!blob) return;
        const url = URL.createObjectURL(blob);
        const stamp = new Date();
        const pad = (value: number) => String(value).padStart(2, "0");
        const name = `signals-${stamp.getFullYear()}${pad(
          stamp.getMonth() + 1,
        )}${pad(stamp.getDate())}-${pad(stamp.getHours())}${pad(
          stamp.getMinutes(),
        )}${pad(stamp.getSeconds())}.png`;
        triggerDownload(url, name);
        window.setTimeout(() => URL.revokeObjectURL(url), 2_000);
      }, "image/png");
    };
    return () => {
      exportRef.current = null;
    };
  });

  /// Which lane is under the pointer. Reorder drags clamp above/below the
  /// stack to the first/last lane; a plain click outside the lanes does not
  /// start a drag.
  const laneAt = (clientY: number, clampOutside = false): number | null => {
    const canvas = canvasRef.current;
    if (!canvas || series.length === 0) return null;
    const rect = canvas.getBoundingClientRect();
    const laneH = Math.max(1, (rect.height - TOP - AXIS_H) / series.length);
    const y = clientY - rect.top;
    if (y < TOP || y >= TOP + laneH * series.length) {
      if (!clampOutside) return null;
      return y < TOP ? 0 : series.length - 1;
    }
    return clamp(Math.floor((y - TOP) / laneH), 0, series.length - 1);
  };

  const viewWindow = () => {
    const end =
      view.endS === null
        ? timeBounds.last
        : clamp(
            view.endS,
            timeBounds.first + view.windowS,
            timeBounds.last,
          );
    return {
      first: timeBounds.first,
      last: timeBounds.last,
      start: end - view.windowS,
      end,
    };
  };

  const cursorTolerance = () =>
    Math.max(1e-9, (view.windowS / plotWidth()) * 2);

  const snapTime = (t: number): number => {
    const lists = series.map((signal) => signal.points);
    return nearestSampleTime(lists, t, cursorTolerance() * 2.5) ?? t;
  };

  const placeCursorAt = (t: number) => {
    if (series.length === 0 && !hasReadout) return;
    const { start, end } = viewWindow();
    const from = Math.max(start, timeBounds.first);
    const to = Math.min(end, timeBounds.last);
    if (!(to > from)) return;
    const at = clamp(snapTime(clamp(t, from, to)), from, to);
    const tolerance = cursorTolerance();
    if (cursors.some((cursor) => Math.abs(cursor.t - at) <= tolerance)) {
      return;
    }
    const id = onAddCursor(at);
    setActiveCursorId(id);
    canvasRef.current?.focus({ preventScroll: true });
  };

  const addCursor = () => {
    if (series.length === 0 && !hasReadout) return;
    const { start, end } = viewWindow();
    // Only count the part of the window that actually holds samples, so a
    // freshly started run does not drop the cursor into empty time.
    const from = Math.max(start, timeBounds.first);
    const to = Math.min(end, timeBounds.last);
    const tolerance = cursorTolerance();
    const center = freeCursorTime(
      from,
      to,
      cursors.map((cursor) => cursor.t),
      tolerance,
    );
    if (center === null) return;
    const at = clamp(snapTime(center), from, to);
    if (cursors.some((cursor) => Math.abs(cursor.t - at) <= tolerance)) {
      return;
    }
    const id = onAddCursor(at);
    setActiveCursorId(id);
    canvasRef.current?.focus({ preventScroll: true });
  };

  const nudgeCursor = (direction: -1 | 1): boolean => {
    const id = activeCursorId ?? cursors[cursors.length - 1]?.id;
    const cursor = cursors.find((item) => item.id === id);
    if (!cursor) return false;
    const lists = series.map((signal) => signal.points);
    const next =
      direction > 0
        ? nextSampleTime(lists, cursor.t)
        : prevSampleTime(lists, cursor.t);
    if (next !== null) {
      onMoveCursor(cursor.id, next);
      return true;
    }
    if (lists.every((points) => points.length === 0)) {
      onMoveCursor(
        cursor.id,
        cursor.t + direction * (view.windowS / plotWidth()),
      );
    }
    return true;
  };

  const cursorAt = (clientX: number, clientY: number): number | null => {
    const canvas = canvasRef.current;
    if (
      !canvas ||
      (series.length === 0 && !hasReadout) ||
      cursors.length === 0
    ) {
      return null;
    }
    const rect = canvas.getBoundingClientRect();
    if (clientY < rect.top + TOP || clientY > rect.bottom - AXIS_H) {
      return null;
    }
    const plotW = plotWidthFor(rect.width, rect.height, series.length, overlay);
    const { start, end } = viewWindow();
    let hit: { id: number; distance: number } | null = null;
    for (const cursor of cursors) {
      if (cursor.t < start || cursor.t > end) continue;
      const x = GUTTER + ((cursor.t - start) / view.windowS) * plotW;
      const distance = Math.abs(clientX - rect.left - x);
      if (distance <= 5 && (!hit || distance < hit.distance)) {
        hit = { id: cursor.id, distance };
      }
    }
    return hit?.id ?? null;
  };

  const timeAt = (clientX: number): number => {
    const canvas = canvasRef.current;
    if (!canvas) return 0;
    const rect = canvas.getBoundingClientRect();
    const plotW = plotWidthFor(rect.width, rect.height, series.length, overlay);
    const { start, end } = viewWindow();
    const frac = clamp((clientX - rect.left - GUTTER) / plotW, 0, 1);
    return start + frac * (end - start);
  };

  useEffect(() => {
    yMemoryRef.current.clear();
    yMemorySeenRef.current.clear();
  }, [measuring]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const colors = palette(theme);
    const labels = cursorLabels(cursors);
    const aIndex = labels.indexOf("A");
    const bIndex = labels.indexOf("B");
    const cursorA = aIndex >= 0 ? cursors[aIndex] : undefined;
    const cursorB = bIndex >= 0 ? cursors[bIndex] : undefined;

    const draw = () => {
      const width = canvas.clientWidth;
      const height = canvas.clientHeight;
      if (width === 0 || height === 0) return;
      const dpr = window.devicePixelRatio || 1;
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(height * dpr);
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, width, height);
      truncatedRef.current = new Set<string>();

      if (series.length === 0 && !hasReadout) {
        binCacheRef.current.clear();
        ctx.fillStyle = colors.signalEmpty;
        ctx.font = "11px 'Segoe UI', sans-serif";
        ctx.textAlign = "center";
        ctx.fillText(
          filtered ? "No lanes match the filter" : "No signals subscribed",
          width / 2,
          height / 2 - 2,
        );
        ctx.fillStyle = colors.signalHint;
        ctx.font = "9px 'Segoe UI', sans-serif";
        ctx.fillText(
          filtered
            ? "Clear or adjust the quick search and funnel filter"
            : "Open a project or add signals with + Signals above",
          width / 2,
          height / 2 + 14,
        );
        return;
      }

      const liveKeys = new Set(series.map((signal) => signal.key));
      for (const key of binCacheRef.current.keys()) {
        if (!liveKeys.has(key)) binCacheRef.current.delete(key);
      }

      const live = view.endS === null;
      const range = timeBounds;
      const end = live
        ? range.last
        : clamp(
            view.endS ?? range.last,
            range.first + view.windowS,
            range.last,
          );
      const start = end - view.windowS;
      const lanes = Math.max(1, series.length);
      const laneH = Math.max(1, (height - TOP - AXIS_H) / lanes);
      const plotW = plotWidthFor(width, height, lanes, overlay);
      const drawTimeGrid = (top: number, bottom: number) => {
        ctx.strokeStyle = colors.signalTimeGrid;
        ctx.beginPath();
        for (let i = 0; i <= 4; i += 1) {
          const x = GUTTER + plotW * (i / 4);
          ctx.moveTo(x + 0.5, top);
          ctx.lineTo(x + 0.5, bottom);
        }
        ctx.stroke();
      };

      // Trigger markers: amber dashed lines behind the lanes.
      ctx.save();
      ctx.strokeStyle = colors.signalMarker;
      ctx.globalAlpha = 0.5;
      ctx.lineWidth = 1;
      ctx.setLineDash([3, 4]);
      ctx.beginPath();
      for (const marker of markers) {
        if (marker < start || marker > end) continue;
        const x = GUTTER + ((marker - start) / view.windowS) * plotW + 0.5;
        ctx.moveTo(x, TOP);
        ctx.lineTo(x, height - AXIS_H);
      }
      ctx.stroke();
      ctx.restore();

      ctx.font = "10px 'Segoe UI', sans-serif";
      ctx.textBaseline = "alphabetic";
      ctx.textAlign = "left";

      if (overlay) {
        const plotTop = TOP + 4;
        const plotBottom = height - AXIS_H - 4;
        const plotH = Math.max(1, plotBottom - plotTop);
        drawTimeGrid(TOP, height - AXIS_H);
        ctx.save();
        ctx.beginPath();
        ctx.rect(GUTTER, TOP, width - GUTTER, height - TOP - AXIS_H);
        ctx.clip();
        for (const signal of series) {
          if (overlayHidden.has(signal.key)) continue;
          const color = colors.signals[signal.color % colors.signals.length];
          let min = Number.POSITIVE_INFINITY;
          let max = Number.NEGATIVE_INFINITY;
          for (const [t, value] of signal.points) {
            if (t < start || t > end) continue;
            if (value < min) min = value;
            if (value > max) max = value;
          }
          if (!Number.isFinite(min)) continue;
          const memory = rememberYRange(signal.key, signal.points);
          const scale = chartYRange(
            "auto",
            { min, max },
            ranges?.[signal.key],
            memory,
          );
          let low = scale.min;
          let high = scale.max;
          if (low === high) {
            low -= 0.5;
            high += 0.5;
          }
          const toY = (value: number) =>
            plotBottom - ((value - low) / (high - low)) * plotH;
          const stroke = (
            points: [number, number][],
            offset: number,
            dashed: boolean,
          ) => {
            ctx.strokeStyle = color;
            ctx.lineWidth = 1;
            ctx.globalAlpha = dashed ? 0.45 : 0.9;
            ctx.setLineDash(dashed ? [3, 3] : []);
            ctx.beginPath();
            let started = false;
            for (const [rawT, value] of points) {
              const t = rawT + offset;
              if (t < start || t > end) continue;
              const x = GUTTER + ((t - start) / view.windowS) * plotW;
              const y = toY(value);
              if (!started) {
                ctx.moveTo(x, y);
                started = true;
              } else {
                ctx.lineTo(x, y);
              }
            }
            if (started) ctx.stroke();
          };
          stroke(signal.points, 0, false);
          const ref = reference?.series[signal.key];
          if (reference && ref) stroke(ref, reference.offsetS, true);
        }
        ctx.restore();

        // Compact legend: one row per signal until the gutter runs out.
        const rows = Math.max(
          1,
          Math.floor((height - TOP - AXIS_H - 22) / 13),
        );
        const shown = Math.min(series.length, rows);
        ctx.save();
        ctx.beginPath();
        ctx.rect(0, TOP, GUTTER, height - TOP - AXIS_H);
        ctx.clip();
        ctx.fillStyle = colors.signalMeta;
        ctx.font = "8px 'Segoe UI', sans-serif";
        ctx.fillText("OVERLAY · normalized", 13, TOP + 9);
        for (let i = 0; i < shown; i += 1) {
          const signal = series[i];
          const color = colors.signals[signal.color % colors.signals.length];
          const y = TOP + 24 + i * 13;
          const visible = !overlayHidden.has(signal.key);
          ctx.globalAlpha = visible ? 1 : 0.4;
          ctx.fillStyle = color;
          ctx.fillRect(4, y - 7, 7, 7);
          ctx.fillStyle = colors.signalName;
          ctx.font = "9px 'Segoe UI', sans-serif";
          ctx.fillText(signal.name, 15, y);
          ctx.globalAlpha = 1;
        }
        if (series.length > shown) {
          ctx.fillStyle = colors.signalMeta;
          ctx.font = "8px 'Segoe UI', sans-serif";
          ctx.fillText(`+${series.length - shown} more`, 13, TOP + 30 + shown * 13);
        }
        ctx.restore();
      }

      for (let i = 0; i < series.length; i += 1) {
        if (overlay) break;
        const signal = series[i];
        const top = TOP + i * laneH;
        const color = colors.signals[signal.color % colors.signals.length];
        const yMode = yModes?.[signal.key] ?? "auto";
        if (i % 2 === 1) {
          ctx.fillStyle = colors.signalStripe;
          ctx.fillRect(0, top, width, laneH);
        }
        ctx.strokeStyle = colors.signalLine;
        ctx.beginPath();
        ctx.moveTo(0, top + laneH - 0.5);
        ctx.lineTo(width, top + laneH - 0.5);
        ctx.stroke();
        // Vertical grid belongs under this lane's curve, but above its
        // background stripe.
        drawTimeGrid(top, top + laneH);

        const points = signal.points;
        const from = lowerBound(points, start);
        const to = lowerBound(points, end);
        const visible = to - from;
        const livePoints = liveSeries[i]?.points ?? [];
        const current = livePoints.length
          ? livePoints[livePoints.length - 1][1]
          : null;

        // Gutter: colour tab, name, then bus/current value. A short lane
        // (split pane) keeps only the name so neighbouring labels do not
        // overlap.
        const compactLane = laneH < 30;
        ctx.fillStyle = color;
        ctx.fillRect(4, top + 4, 3, Math.max(8, laneH - 8));
        ctx.fillStyle = colors.signalName;
        ctx.font = `${compactLane ? 9 : 10}px 'Segoe UI', sans-serif`;
        const nameText = fitText(ctx, signal.name, GUTTER - 17);
        if (nameText !== signal.name) truncatedRef.current.add(signal.key);
        ctx.fillText(
          nameText,
          13,
          compactLane ? top + laneH / 2 + 3 : top + 13,
        );
        const unit = signal.unit ? ` ${signal.unit}` : "";
        if (!compactLane) {
          ctx.fillStyle = colors.signalMeta;
          ctx.font = "9px 'Cascadia Mono', Consolas, monospace";
          ctx.fillText(
            `${signal.bus} · ${current === null ? "—" : valueText(current)}${unit}`,
            13,
            top + 25,
          );
        }

        if (visible <= 0) {
          ctx.fillStyle = colors.signalNoSamples;
          ctx.font = "9px 'Segoe UI', sans-serif";
          ctx.fillText(
            livePoints.length === 0
              ? "no samples in this log"
              : "no samples in view",
            GUTTER + 8,
            top + laneH / 2 + 3,
          );
          continue;
        }

        if (fullscreen && laneH >= 52 && cursorA && cursorB) {
          const first = sampleAt(points, cursorA.t);
          const second = sampleAt(points, cursorB.t);
          if (first !== null && second !== null) {
            ctx.fillStyle = colors.signalMeta;
            ctx.font = "9px 'Cascadia Mono', Consolas, monospace";
            ctx.fillText(
              `Δ ${valueText(second - first)}${unit}`,
              13,
              top + 39,
            );
          }
        }

        let raw = visible <= Math.max(1, Math.floor(plotW));
        let step = 0;
        let bins: MinMaxBin[] | null = null;
        let binFrom = 0;
        let binTo = 0;
        let min = Number.POSITIVE_INFINITY;
        let max = Number.NEGATIVE_INFINITY;

        if (raw) {
          for (let k = from; k < to; k += 1) {
            const value = points[k][1];
            if (value < min) min = value;
            if (value > max) max = value;
          }
        } else {
          step = pickBinStep(view.windowS, plotW);
          const cached = binCacheRef.current.get(signal.key);
          const updated = cached
            ? updateBins(cached, points, step)
            : rebuildBins(points, step);
          binCacheRef.current.set(signal.key, updated);
          bins = updated.bins;
          [binFrom, binTo] = visibleBinRange(bins, step, start, end);
          for (let i = binFrom; i < binTo; i += 1) {
            const bin = bins[i];
            if (bin.min < min) min = bin.min;
            if (bin.max > max) max = bin.max;
          }
        }

        // A very short or edge-clipped range may produce no bins; fall back
        // to the raw samples for this lane.
        if (min === Number.POSITIVE_INFINITY) {
          raw = true;
          for (let k = from; k < to; k += 1) {
            const value = points[k][1];
            if (value < min) min = value;
            if (value > max) max = value;
          }
        }

        const memory = rememberYRange(signal.key, signal.points);
        const scale = chartYRange(
          yMode,
          { min, max },
          ranges?.[signal.key],
          memory,
        );
        let low = scale.min;
        let high = scale.max;
        if (!Number.isFinite(low) || !Number.isFinite(high)) {
          low = 0;
          high = 1;
        }
        if (low === high) {
          low -= 1;
          high += 1;
        }
        const plotTop = top + 4;
        const plotH = laneH - 8;
        // Nice ticks plus faint horizontal rules give a stable scale; the
        // zero line stands out for bipolar signals. Below 24px of plot the
        // axis drops out entirely rather than stacking unreadable numbers.
        const axisRight = GUTTER + plotW;
        const maxTicks =
          plotH >= 160 ? 6 : plotH >= 128 ? 5 : plotH >= 96 ? 4 : 3;
        const precise =
          plotH >= 24 ? niceAxis(low, high, maxTicks, plotH) : null;
        let ticks: number[] = [];
        if (precise) {
          low = precise.low;
          high = precise.high;
          ticks = precise.ticks;
        } else {
          const span = high - low;
          low -= span * 0.1;
          high += span * 0.1;
          if (plotH >= 24) ticks = niceTicks(low, high, maxTicks, plotH);
        }
        const y = (value: number) =>
          plotTop + plotH - ((value - low) / (high - low)) * plotH;

        if (ticks.length > 0) {
          ctx.strokeStyle = colors.signalTimeGrid;
          ctx.beginPath();
          for (const value of ticks) {
            const gy = y(value) + 0.5;
            ctx.moveTo(GUTTER, gy);
            ctx.lineTo(axisRight, gy);
          }
          ctx.stroke();

          if (low < 0 && high > 0) {
            const gy = y(0) + 0.5;
            ctx.strokeStyle = colors.signalMidLine;
            ctx.beginPath();
            ctx.moveTo(GUTTER, gy);
            ctx.lineTo(axisRight, gy);
            ctx.stroke();
          }

          ctx.strokeStyle = colors.signalMidLine;
          ctx.beginPath();
          for (const value of ticks) {
            const gy = y(value) + 0.5;
            ctx.moveTo(axisRight, gy);
            ctx.lineTo(axisRight + 4, gy);
          }
          ctx.stroke();

          ctx.fillStyle = colors.signalMeta;
          ctx.font = "10px 'Cascadia Mono', Consolas, monospace";
          ctx.textAlign = "left";
          for (const value of ticks) {
            // Edge ticks sit on the lane boundary; keep their labels inside
            // the lane so neighbouring lanes do not stack two numbers.
            const baseline = clamp(
              y(value) + 3.5,
              top + 10,
              top + laneH - 4,
            );
            ctx.fillText(axisText(value), axisRight + 7, baseline);
          }
        }

        // A Memory/DBC scale can be narrower than the samples a range query
        // just returned. Clip to this lane so an out-of-range value cannot
        // paint a vertical line through the neighbouring lanes.
        ctx.save();
        ctx.beginPath();
        ctx.rect(GUTTER, plotTop, plotW, plotH);
        ctx.clip();
        if (raw) {
          ctx.strokeStyle = color;
          ctx.globalAlpha = 1;
          ctx.lineWidth = 1.2;
          ctx.beginPath();
          let started = false;
          for (let k = from; k < to; k += 1) {
            const [t, value] = points[k];
            const x = GUTTER + ((t - start) / view.windowS) * plotW;
            if (!started) {
              ctx.moveTo(x, y(value));
              started = true;
            } else {
              ctx.lineTo(x, y(value));
            }
          }
          ctx.stroke();
          // Sparse windows keep the sample points visible so a reader can
          // see exactly where the curve steps from one message to the next.
          const count = to - from;
          if (count > 0 && plotW / count >= 4) {
            ctx.fillStyle = color;
            for (let k = from; k < to; k += 1) {
              const [t, value] = points[k];
              const x = GUTTER + ((t - start) / view.windowS) * plotW;
              if (x < GUTTER || x > GUTTER + plotW) continue;
              ctx.fillRect(x - 1.5, y(value) - 1.5, 3, 3);
            }
          }
        } else if (bins) {
          ctx.strokeStyle = color;
          ctx.globalAlpha = 0.55;
          ctx.lineWidth = 1;
          ctx.beginPath();
          for (let i = binFrom; i < binTo; i += 1) {
            const bin = bins[i];
            const x =
              GUTTER +
              ((bin.t0 + step / 2 - start) / view.windowS) * plotW +
              0.5;
            ctx.moveTo(x, y(bin.max));
            ctx.lineTo(x, y(bin.min));
          }
          ctx.stroke();

          ctx.globalAlpha = 1;
          ctx.lineWidth = 1.2;
          ctx.beginPath();
          let started = false;
          for (let i = binFrom; i < binTo; i += 1) {
            const bin = bins[i];
            const x =
              GUTTER +
              ((bin.t0 + step / 2 - start) / view.windowS) * plotW +
              0.5;
            if (!started) {
              ctx.moveTo(x, y(bin.last));
              started = true;
            } else {
              ctx.lineTo(x, y(bin.last));
            }
          }
          ctx.stroke();
        }
        ctx.globalAlpha = 1;

        const refPoints = reference?.series[signal.key];
        if (reference && refPoints && refPoints.length > 1) {
          const stride = Math.max(
            1,
            Math.floor(refPoints.length / Math.max(1, plotW * 2)),
          );
          ctx.save();
          ctx.globalAlpha = 0.55;
          ctx.strokeStyle = color;
          ctx.lineWidth = 1;
          ctx.setLineDash([3, 3]);
          ctx.beginPath();
          let refStarted = false;
          for (let ri = 0; ri < refPoints.length; ri += stride) {
            const t = refPoints[ri][0] + reference.offsetS;
            if (t < start || t > end) continue;
            const x = GUTTER + ((t - start) / view.windowS) * plotW;
            const vy = y(refPoints[ri][1]);
            if (!refStarted) {
              ctx.moveTo(x, vy);
              refStarted = true;
            } else {
              ctx.lineTo(x, vy);
            }
          }
          if (refStarted) ctx.stroke();
          ctx.restore();
        }
        ctx.restore();

        if (fullscreen || hoverCursorId !== null) {
          for (let ci = 0; ci < cursors.length; ci += 1) {
            const cursor = cursors[ci];
            if (!fullscreen && cursor.id !== hoverCursorId) continue;
            if (cursor.t < start || cursor.t > end) continue;
            const value = sampleAt(points, cursor.t);
            if (value === null) continue;
            const x = GUTTER + ((cursor.t - start) / view.windowS) * plotW;
            const vy = y(value);
            const labelIndex = labels[ci].charCodeAt(0) - 65;
            const cursorColor =
              colors.cursorColors[labelIndex % colors.cursorColors.length];
            ctx.fillStyle = cursorColor;
            ctx.beginPath();
            ctx.arc(x, vy, 2.2, 0, Math.PI * 2);
            ctx.fill();
            const label = `${labels[ci]} ${valueText(value)}${unit}`;
            ctx.font = "9px 'Cascadia Mono', Consolas, monospace";
            const labelW = ctx.measureText(label).width;
            const onRight = x + 6 + labelW + 8 <= GUTTER + plotW - 8;
            const labelX = onRight ? x + 6 : x - 6 - labelW - 8;
            const labelY = clamp(vy - 6, top + 2, top + laneH - 14);
            ctx.fillStyle = colors.signalTagBg;
            ctx.fillRect(labelX, labelY, labelW + 8, 12);
            ctx.fillStyle = cursorColor;
            ctx.textAlign = "left";
            ctx.fillText(label, labelX + 4, labelY + 9);
          }
        }
      }

      // Shared time axis in absolute measurement seconds. The edge labels
      // tuck inward so a narrow pane or a shorter right margin never clips
      // them.
      ctx.font = "9px 'Cascadia Mono', Consolas, monospace";
      for (let i = 0; i <= 4; i += 1) {
        const frac = i / 4;
        const x = GUTTER + plotW * frac;
        const at = start + (end - start) * frac;
        ctx.fillStyle = colors.signalAxisLabel;
        const label = timeAxisText(at, view.windowS);
        ctx.textAlign = i === 0 ? "left" : i === 4 ? "right" : "center";
        ctx.fillText(label, x, height - 5);
      }

      ctx.textAlign = "left";
      ctx.font = "9px 'Cascadia Mono', Consolas, monospace";
      const timeLabels: {
        x: number;
        color: string;
        text: string;
        w: number;
        labelX: number;
      }[] = [];
      for (let i = 0; i < cursors.length; i += 1) {
        const cursor = cursors[i];
        if (cursor.t < start || cursor.t > end) continue;
        const x = GUTTER + ((cursor.t - start) / view.windowS) * plotW;
        const labelIndex = labels[i].charCodeAt(0) - 65;
        const color = colors.cursorColors[labelIndex % colors.cursorColors.length];
        ctx.strokeStyle = color;
        ctx.globalAlpha = 0.9;
        ctx.lineWidth = cursor.id === activeCursorId ? 1.6 : 1;
        ctx.beginPath();
        ctx.moveTo(x + 0.5, TOP);
        ctx.lineTo(x + 0.5, height - AXIS_H);
        ctx.stroke();
        ctx.globalAlpha = 1;
        const text = `${labels[i]} ${cursor.t.toFixed(3)}s`;
        timeLabels.push({
          x,
          color,
          text,
          w: ctx.measureText(text).width + 8,
          labelX: 0,
        });
      }
      // Nearby cursors would stack their time chips on top of each other:
      // lay the chips out in order, then slide the row back into view.
      timeLabels.sort((a, b) => a.x - b.x);
      let nextLabel = 4;
      for (const entry of timeLabels) {
        entry.labelX = Math.max(entry.x + 4, nextLabel);
        nextLabel = entry.labelX + entry.w + 4;
      }
      const shift = Math.max(0, nextLabel - 4 - (width - 4));
      for (const entry of timeLabels) {
        const labelX = Math.max(4, entry.labelX - shift);
        ctx.fillStyle = colors.signalTagBg;
        ctx.fillRect(labelX, TOP + 2, entry.w, 12);
        ctx.fillStyle = entry.color;
        ctx.fillText(entry.text, labelX + 4, TOP + 10);
      }

      if (series.length === 0) {
        ctx.fillStyle = colors.signalEmpty;
        ctx.font = "11px 'Segoe UI', sans-serif";
        ctx.textAlign = "center";
        ctx.fillText(
          readCount === 1
            ? "1 read-only signal"
            : `${readCount} read-only signals`,
          width / 2,
          TOP + laneH / 2 - 2,
        );
        ctx.fillStyle = colors.signalHint;
        ctx.font = "9px 'Segoe UI', sans-serif";
        ctx.fillText(
          "Values follow the cursor below",
          width / 2,
          TOP + laneH / 2 + 14,
        );
        ctx.textAlign = "left";
      }

      if (reorder) {
        const top = TOP + reorder.from * laneH;
        ctx.fillStyle = colors.signalDrag;
        ctx.fillRect(0, top, width, laneH);
        ctx.strokeStyle = colors.signalAccent;
        ctx.lineWidth = 1;
        ctx.strokeRect(0.5, top + 0.5, width - 1, laneH - 1);
        if (reorder.to !== reorder.from) {
          const marker =
            TOP +
            (reorder.to > reorder.from ? reorder.to + 1 : reorder.to) * laneH;
          ctx.fillStyle = colors.signalAccent;
          ctx.fillRect(0, marker - 1, width, 2);
        }
      }

      ctx.textAlign = "right";
      ctx.font = "9px 'Segoe UI', sans-serif";
      const tag = !measuring
        ? "STOPPED"
        : paused
          ? "PAUSED"
          : live
            ? "LIVE"
            : "HOLD · double-click to follow";
      const tagWidth = ctx.measureText(tag).width;
      ctx.fillStyle = colors.signalTagBg;
      ctx.fillRect(width - tagWidth - 16, 1, tagWidth + 14, 12);
      ctx.fillStyle = live && measuring && !paused
        ? colors.signalLive
        : colors.signalHold;
      ctx.fillText(tag, width - 8, 10);
    };

    draw();
    const observer = new ResizeObserver(draw);
    observer.observe(canvas);
    return () => observer.disconnect();
  }, [
    series,
    view,
    markers,
    theme,
    reorder,
    cursors,
    fullscreen,
    hoverCursorId,
    activeCursorId,
    measuring,
    paused,
    reference,
    overlay,
    overlayHidden,
    hasReadout,
    readRange,
    readCount,
    yModes,
    ranges,
  ]);

  const plotWidth = () => {
    const canvas = canvasRef.current;
    return plotWidthFor(
      canvas?.clientWidth ?? 0,
      canvas?.clientHeight ?? 0,
      series.length,
      overlay,
    );
  };
  const menuSignal = laneMenu ? series[laneMenu.index] : undefined;
  const menuYMode = menuSignal ? (yModes?.[menuSignal.key] ?? "auto") : "auto";
  const cursorLabelList = cursorLabels(cursors);
  const cursorA =
    cursorLabelList.indexOf("A") >= 0
      ? cursors[cursorLabelList.indexOf("A")]
      : undefined;
  const cursorB =
    cursorLabelList.indexOf("B") >= 0
      ? cursors[cursorLabelList.indexOf("B")]
      : undefined;
  const cursorMenuIndex = cursorMenu
    ? cursors.findIndex((cursor) => cursor.id === cursorMenu.id)
    : -1;
  const cursorMenuCursor =
    cursorMenuIndex >= 0 ? cursors[cursorMenuIndex] : undefined;
  /// Centering only moves a window that is narrower than the recording; when
  /// the view already spans everything, the clamped end is the live edge.
  const cursorCenterEnd =
    cursorMenuCursor === undefined
      ? 0
      : clamp(
          cursorMenuCursor.t + view.windowS / 2,
          timeBounds.first + view.windowS,
          timeBounds.last,
        );
  const cursorCanCenter =
    cursorMenuCursor !== undefined &&
    Math.abs(cursorCenterEnd - viewWindow().end) > 1e-9;

  return (
    <div class="signal-chart-wrap">
      <canvas
        class={`signal-chart ${reorder ? "reordering" : ""} ${hoverCursorId !== null ? "cursor-hover" : ""}`}
        ref={canvasRef}
        aria-label="Live signal curves"
        tabIndex={0}
        title={
          overlay
            ? "Click a legend row to show or hide a signal · drag a cursor to move it · Shift+click adds a cursor · ←/→ steps it · wheel zooms"
            : "Drag a signal name to reorder · drag a cursor to move it · Shift+click adds a cursor · ←/→ steps it · wheel zooms"
        }
        onKeyDown={(event) => {
          if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
          if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
            return;
          }
          if (nudgeCursor(event.key === "ArrowLeft" ? -1 : 1)) {
            event.preventDefault();
          }
        }}
        onWheel={(event) => {
          event.preventDefault();
          const canvas = canvasRef.current;
          if (!canvas) return;
          const rect = canvas.getBoundingClientRect();
          const plotW = plotWidth();
          const frac = clamp(
            (event.clientX - rect.left - GUTTER) / plotW,
            0,
            1,
          );
          const nextWindow = clamp(
            view.windowS * Math.exp(event.deltaY * 0.0015),
            MIN_CHART_WINDOW_S,
            MAX_CHART_WINDOW_S,
          );
          const end = liveEnd;
          const at = end - view.windowS + frac * view.windowS;
          const nextEnd = clamp(
            at + (1 - frac) * nextWindow,
            timeBounds.first + nextWindow,
            timeBounds.last,
          );
          // Zooming must not take the chart out of LIVE; only a pan changes
          // whether the window follows the newest sample.
          onView((old) => ({
            windowS: nextWindow,
            endS: old.endS === null ? null : nextEnd,
          }));
        }}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          setNameTip(null);
          event.currentTarget.focus({ preventScroll: true });
          if (event.shiftKey) {
            const rect = event.currentTarget.getBoundingClientRect();
            if (event.clientX - rect.left >= GUTTER) {
              placeCursorAt(timeAt(event.clientX));
            }
            event.preventDefault();
            return;
          }
          const cursor = cursorAt(event.clientX, event.clientY);
          if (cursor !== null) {
            setHoverCursorId(cursor);
            setActiveCursorId(cursor);
            event.currentTarget.setPointerCapture(event.pointerId);
            cursorDragRef.current = cursor;
            return;
          }
          setHoverCursorId(null);
          const rect = event.currentTarget.getBoundingClientRect();
          if (event.clientX - rect.left < GUTTER) {
            if (overlay) {
              const rows = Math.max(
                1,
                Math.floor((rect.height - TOP - AXIS_H - 22) / 13),
              );
              const index = Math.floor(
                (event.clientY - rect.top - (TOP + 24)) / 13,
              );
              if (index >= 0 && index < Math.min(series.length, rows)) {
                const key = series[index].key;
                setOverlayHidden((old) => {
                  const next = new Set(old);
                  if (next.has(key)) next.delete(key);
                  else next.add(key);
                  return next;
                });
              }
              return;
            }
            const lane = laneAt(event.clientY);
            if (lane === null || series[lane].key.startsWith("derived:")) return;
            event.currentTarget.setPointerCapture(event.pointerId);
            reorderRef.current = { key: series[lane].key, from: lane, to: lane };
            setReorder({ from: lane, to: lane });
            return;
          }
          event.currentTarget.setPointerCapture(event.pointerId);
          dragRef.current = {
            x: event.clientX,
            endS: liveEnd,
          };
          onView((old) => ({ ...old, endS: liveEnd }));
        }}
        onPointerMove={(event) => {
          const cursor = cursorDragRef.current;
          if (cursor !== null) {
            setHoverCursorId(cursor);
            onMoveCursor(cursor, snapTime(timeAt(event.clientX)));
            return;
          }
          const reordering = reorderRef.current;
          if (reordering) {
            setHoverCursorId(null);
            const to = laneAt(event.clientY, true) ?? reordering.to;
            if (to !== reordering.to) {
              reorderRef.current = { ...reordering, to };
              setReorder({ from: reordering.from, to });
            }
            return;
          }
          const drag = dragRef.current;
          if (!drag) {
            const over = cursorAt(event.clientX, event.clientY);
            if (over !== hoverCursorId) setHoverCursorId(over);
            const rect = event.currentTarget.getBoundingClientRect();
            const lane =
              over === null && !overlay && event.clientX - rect.left < GUTTER
                ? laneAt(event.clientY)
                : null;
            const signal = lane === null ? undefined : series[lane];
            const tip =
              signal && truncatedRef.current.has(signal.key)
                ? {
                    x: event.clientX - rect.left + 12,
                    y: event.clientY - rect.top - 8,
                    text: signal.name,
                  }
                : null;
            setNameTip((old) => {
              if (!old && !tip) return old;
              if (
                old &&
                tip &&
                old.text === tip.text &&
                Math.abs(old.x - tip.x) < 1 &&
                Math.abs(old.y - tip.y) < 1
              ) {
                return old;
              }
              return tip;
            });
            return;
          }
          setHoverCursorId(null);
          const delta =
            ((drag.x - event.clientX) / plotWidth()) * view.windowS;
          const nextEnd = clamp(
            drag.endS + delta,
            timeBounds.first + view.windowS,
            timeBounds.last,
          );
          onView((old) => ({
            ...old,
            endS: nextEnd >= timeBounds.last ? null : nextEnd,
          }));
        }}
        onPointerUp={(event) => {
          const cursor = cursorDragRef.current;
          cursorDragRef.current = null;
          const reordering = reorderRef.current;
          reorderRef.current = null;
          setReorder(null);
          dragRef.current = null;
          if (event.currentTarget.hasPointerCapture(event.pointerId)) {
            event.currentTarget.releasePointerCapture(event.pointerId);
          }
          if (cursor !== null) return;
          if (reordering && reordering.to !== reordering.from) {
            onReorder(reordering.key, reordering.to);
          }
        }}
        onPointerCancel={() => {
          cursorDragRef.current = null;
          reorderRef.current = null;
          setReorder(null);
          dragRef.current = null;
          setHoverCursorId(null);
          setNameTip(null);
        }}
        onPointerLeave={() => {
          if (
            cursorDragRef.current === null &&
            reorderRef.current === null &&
            dragRef.current === null
          ) {
            setHoverCursorId(null);
            setNameTip(null);
          }
        }}
        onDblClick={(event) => {
          if (event.shiftKey) return;
          const rect = event.currentTarget.getBoundingClientRect();
          if (event.clientX - rect.left >= GUTTER) {
            // Re-enter LIVE without discarding the current time zoom.
            onView((old) => ({ ...old, endS: null }));
          }
        }}
        onContextMenu={(event) => {
          const cursor = cursorAt(event.clientX, event.clientY);
          if (cursor !== null) {
            event.preventDefault();
            setLaneMenu(null);
            setHoverCursorId(cursor);
            setActiveCursorId(cursor);
            setCursorMenu({ x: event.clientX, y: event.clientY, id: cursor });
            return;
          }
          const rect = event.currentTarget.getBoundingClientRect();
          if (overlay || event.clientX - rect.left >= GUTTER) return;
          const lane = laneAt(event.clientY);
          if (lane === null) return;
          event.preventDefault();
          setCursorMenu(null);
          setLaneMenu({
            x: event.clientX,
            y: event.clientY,
            index: lane,
          });
        }}
      />
      {nameTip && (
        <div
          class="signal-name-tip"
          role="tooltip"
          style={{ left: `${nameTip.x}px`, top: `${nameTip.y}px` }}
        >
          {nameTip.text}
        </div>
      )}
      {showCursorTools && (
        <div class="chart-cursor-tools">
          <button
            type="button"
            disabled={series.length === 0 && !hasReadout}
            title="Add a time cursor at the middle of the visible data"
            onClick={addCursor}
          >
            + Cursor
          </button>
          {cursors.length > 0 && (
            <button
              type="button"
              title="Remove all time cursors"
              onClick={() => {
                setActiveCursorId(null);
                onClearCursors();
              }}
            >
              Clear
            </button>
          )}
          {onToggleOverlay && (
            <button
              type="button"
              class={overlay ? "on" : ""}
              title={
                overlay
                  ? "Back to one lane per signal"
                  : "Overlay all signals on one normalized plot"
              }
              onClick={onToggleOverlay}
            >
              Overlay
            </button>
          )}
          {cursorA && cursorB && (
            <span
              class="chart-cursor-delta"
              title="Time between cursors A and B"
            >
              Δt {Math.abs(cursorB.t - cursorA.t).toFixed(3)}s
            </span>
          )}
          {onOpenReference && (
            <button
              type="button"
              title="Overlay an aligned CSV from a previous run"
              onClick={onOpenReference}
            >
              Ref…
            </button>
          )}
          {reference && (
            <span
              class="reference-chip"
              title={`Reference ${reference.name}; its time + ${reference.offsetS.toFixed(3)} s is matched to the live time`}
            >
              REF {reference.offsetS >= 0 ? "+" : ""}
              {reference.offsetS.toFixed(3)}s
            </span>
          )}
        </div>
      )}
      {cursorMenu && cursorMenuCursor && (
        <ContextMenu
          x={cursorMenu.x}
          y={cursorMenu.y}
          label={`Cursor ${cursorLabelList[cursorMenuIndex]} actions`}
          heading={`Cursor ${cursorLabelList[cursorMenuIndex]} · ${cursorMenuCursor.t.toFixed(6)} s`}
          items={[
            {
              label: "Center view on cursor",
              title: cursorCanCenter
                ? "Freeze the time window with this cursor in the middle"
                : "Zoom in first; this window already spans the whole recording",
              disabled: !cursorCanCenter,
              onSelect: () => {
                onView((old) => ({ ...old, endS: cursorCenterEnd }));
              },
            },
            { label: "sep-cursor", separator: true },
            {
              label: "Remove cursor",
              danger: true,
              onSelect: () => {
                setHoverCursorId(null);
                setActiveCursorId(null);
                onRemoveCursor(cursorMenuCursor.id);
              },
            },
            ...(cursors.length > 1
              ? [
                  {
                    label: "Clear all cursors",
                    onSelect: () => {
                      setHoverCursorId(null);
                      setActiveCursorId(null);
                      onClearCursors();
                    },
                  },
                ]
              : []),
          ]}
          onClose={() => setCursorMenu(null)}
        />
      )}
      {laneMenu && menuSignal && (
        <ContextMenu
          x={Math.min(laneMenu.x, window.innerWidth - 190)}
          y={Math.min(laneMenu.y, window.innerHeight - 340)}
          label="Signal lane actions"
          items={[
            {
              label: "Add to Values",
              onSelect: () => onSignalAction(menuSignal.key, "values"),
            },
            {
              label: "Add to State",
              onSelect: () => onSignalAction(menuSignal.key, "state"),
            },
            {
              label: "Trigger on this signal",
              title: "Add a trigger rule watched at this signal",
              disabled: !onTriggerSignal,
              onSelect: () => onTriggerSignal?.(menuSignal.key),
            },
            { label: "sep-watch", separator: true },
            {
              label: "Move up",
              disabled: laneMenu.index === 0,
              onSelect: () => onReorder(menuSignal.key, laneMenu.index - 1),
            },
            {
              label: "Move down",
              disabled: laneMenu.index === series.length - 1,
              onSelect: () => onReorder(menuSignal.key, laneMenu.index + 1),
            },
            { label: "sep-order", separator: true },
            ...(
              [
                ["auto", "Y: Auto", "Fit the values visible in the time window"],
                [
                  "memory",
                  "Y: Memory",
                  "Remember every value seen in this run; the range only grows",
                ],
                ["dbc", "Y: DBC range", "Use the declared communication min/max"],
              ] as const
            ).map(([mode, label, hint]) => ({
              label: `${menuYMode === mode ? "✓ " : ""}${label}`,
              title: hint,
              onSelect: () => onYMode?.(menuSignal.key, mode),
            })),
            { label: "sep-y", separator: true },
            {
              label: "Remove from chart",
              danger: true,
              onSelect: () => onSignalAction(menuSignal.key, "remove"),
            },
          ]}
          onClose={() => setLaneMenu(null)}
        />
      )}
    </div>
  );
}
