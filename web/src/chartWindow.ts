import type { SignalSeries } from "./types";

/// The whole measurement is retained up to the history memory budget; the
/// chart's time window is not capped at an hour. 30 days is a practical
/// upper bound for the zoom/saved-view arithmetic.
export const MAX_CHART_WINDOW_S = 30 * 24 * 3_600;

/// Maximum zoom-in: the visible window never gets narrower than 100 ms.
export const MIN_CHART_WINDOW_S = 0.1;

/// The full span covered by the plotted series, in seconds. `null` when no
/// series carries a usable pair of timestamps.
export function chartSpanS(
  series: Pick<SignalSeries, "points">[],
): number | null {
  let first = Number.POSITIVE_INFINITY;
  let last = Number.NEGATIVE_INFINITY;
  for (const entry of series) {
    if (entry.points.length === 0) continue;
    const start = entry.points[0][0];
    const end = entry.points[entry.points.length - 1][0];
    if (start < first) first = start;
    if (end > last) last = end;
  }
  if (!Number.isFinite(first) || !Number.isFinite(last) || last <= first) {
    return null;
  }
  return last - first;
}
