import type { ComponentChildren } from "preact";
import { useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import type { StatsRow } from "../types";
import { EmptyState } from "./EmptyState";
import {
  ColumnResizeHandle,
  useColumnWidths,
  type ColumnWidthDef,
} from "../tableColumns";

/// The message name absorbs the remaining width; the numeric columns keep
/// their distance and can be dragged, like Trace. Bus/Min/Max appear only when
/// this page (not the whole window) has room for them.
const STATS_COLUMNS: ColumnWidthDef[] = [
  { id: "message", width: 0, min: 0, max: 0, flex: true },
  { id: "bus", width: 50, min: 36, max: 120 },
  { id: "count", width: 60, min: 50, max: 110 },
  { id: "avg", width: 58, min: 48, max: 110 },
  { id: "min", width: 55, min: 45, max: 110 },
  { id: "max", width: 55, min: 45, max: 110 },
  { id: "jitter", width: 60, min: 50, max: 110 },
  { id: "share", width: 50, min: 44, max: 110 },
];

const STATS_COLUMNS_KEY = "roxy-can-web.stats-columns";
/// Fixed row height matches `.data-table td { height: 21px }`; a big replay
/// can hold thousands of aggregated IDs, so only the viewport rows render.
const STATS_ROW_H = 21;
const STATS_OVERSCAN = 4;

type StatsSortKey =
  | "message"
  | "bus"
  | "count"
  | "avg"
  | "min"
  | "max"
  | "jitter"
  | "share";

function statsNumber(value: string): number {
  return Number.parseFloat(value) || 0;
}

function statsKey(row: StatsRow): string {
  return `${row.bus}\u0000${row.label}`;
}

function compareStats(a: StatsRow, b: StatsRow, key: StatsSortKey): number {
  switch (key) {
    case "message":
      return a.label.localeCompare(b.label);
    case "bus":
      return a.bus.localeCompare(b.bus);
    case "count":
      return a.count - b.count;
    case "avg":
      return statsNumber(a.avgMs) - statsNumber(b.avgMs);
    case "min":
      return statsNumber(a.minMs) - statsNumber(b.minMs);
    case "max":
      return statsNumber(a.maxMs) - statsNumber(b.maxMs);
    case "jitter":
      return statsNumber(a.jitterMs) - statsNumber(b.jitterMs);
    case "share":
      return statsNumber(a.share) - statsNumber(b.share);
  }
}

export function StatsTable({
  rows,
  filtered = false,
  empty,
  columnWidths,
  onColumnWidthsChange,
}: {
  rows: StatsRow[];
  filtered?: boolean;
  /// Replaces the table empty state when no bus/project is open.
  empty?: ComponentChildren;
  /// Widths from the project workspace; localStorage is only the fallback.
  columnWidths?: unknown;
  onColumnWidthsChange?: (widths: Record<string, number>) => void;
}) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const [available, setAvailable] = useState(0);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(480);
  const showBus = available >= 480;
  const showRange = available >= 700;
  const resizeOrder = [
    ...(showBus ? ["bus"] : []),
    "count",
    "avg",
    ...(showRange ? ["min", "max"] : []),
    "jitter",
    "share",
  ];
  const { widths, startResize } = useColumnWidths(
    STATS_COLUMNS_KEY,
    STATS_COLUMNS,
    {
      widths: columnWidths,
      onChange: onColumnWidthsChange,
      order: resizeOrder,
    },
  );
  const [sort, setSort] = useState<{
    key: StatsSortKey;
    dir: "asc" | "desc";
    order: string[];
  } | null>(null);
  const sortKey = sort?.key ?? null;
  const sortDir = sort?.dir ?? "asc";
  const sortedRows = useMemo(() => {
    if (!sort) return rows;
    const byKey = new Map(rows.map((row) => [statsKey(row), row]));
    const ordered = sort.order
      .map((key) => byKey.get(key))
      .filter((row): row is StatsRow => !!row);
    const seen = new Set(sort.order);
    const fresh = rows.filter((row) => !seen.has(statsKey(row)));
    // New arrivals stay on top; the clicked order is a stable snapshot.
    return [...fresh, ...ordered];
  }, [rows, sort]);
  const statsOrder = (key: StatsSortKey, dir: "asc" | "desc") => {
    const sign = dir === "asc" ? 1 : -1;
    return [...rows]
      .sort((a, b) => sign * compareStats(a, b, key))
      .map(statsKey);
  };
  const cycleSort = (key: StatsSortKey) => {
    setSort((old) => {
      if (!old || old.key !== key) {
        return { key, dir: "asc", order: statsOrder(key, "asc") };
      }
      if (old.dir === "asc") {
        return { key, dir: "desc", order: statsOrder(key, "desc") };
      }
      return null;
    });
  };
  const sortButton = (label: string, key: StatsSortKey) => (
    <button
      type="button"
      class={`th-sort ${sortKey === key ? "on" : ""}`}
      onClick={() => cycleSort(key)}
      title={`Sort by ${label.toLowerCase()}`}
    >
      {label}
      {sortKey === key && (sortDir === "asc" ? " ▲" : " ▼")}
    </button>
  );
  useLayoutEffect(() => {
    const element = wrapRef.current;
    if (!element) return;
    const update = () => {
      setAvailable(element.clientWidth);
      setViewport(element.clientHeight);
    };
    update();
    const observer = new ResizeObserver(update);
    observer.observe(element);
    return () => observer.disconnect();
  }, [rows.length === 0]);
  useLayoutEffect(() => {
    const element = wrapRef.current;
    if (!element) return;
    const max = Math.max(
      0,
      sortedRows.length * STATS_ROW_H - element.clientHeight,
    );
    if (element.scrollTop > max) {
      element.scrollTop = max;
      setScrollTop(max);
    }
  }, [sortedRows.length]);
  if (rows.length === 0) {
    if (empty) return <>{empty}</>;
    return (
      <EmptyState
        title={filtered ? "No matching statistics" : "No statistics yet"}
        hint={
          filtered
            ? "Adjust or clear the bus or message filter."
            : "Start a measurement or open a log to collect counts, cycle times and jitter."
        }
      />
    );
  }
  const total = sortedRows.length;
  const start = Math.max(
    0,
    Math.floor(scrollTop / STATS_ROW_H) - STATS_OVERSCAN,
  );
  const end = Math.min(
    total,
    start + Math.ceil(viewport / STATS_ROW_H) + STATS_OVERSCAN * 2,
  );
  const topHeight = start * STATS_ROW_H;
  const bottomHeight = Math.max(0, (total - end) * STATS_ROW_H);
  const columnCount = 5 + (showBus ? 1 : 0) + (showRange ? 2 : 0);
  return (
    <div
      class="table-scroll"
      ref={wrapRef}
      onScroll={(event) =>
        setScrollTop((event.currentTarget as HTMLDivElement).scrollTop)
      }
    >
      <table class="data-table stats-table">
        <colgroup>
          <col />
          {showBus && <col style={{ width: `${widths.bus}px` }} />}
          <col style={{ width: `${widths.count}px` }} />
          <col style={{ width: `${widths.avg}px` }} />
          {showRange && <col style={{ width: `${widths.min}px` }} />}
          {showRange && <col style={{ width: `${widths.max}px` }} />}
          <col style={{ width: `${widths.jitter}px` }} />
          <col style={{ width: `${widths.share}px` }} />
        </colgroup>
        <thead>
          <tr>
            <th>{sortButton("Message", "message")}</th>
            {showBus && (
              <th>
                {sortButton("Bus", "bus")}
                <ColumnResizeHandle
                  onResize={(event) => startResize(event, "bus")}
                />
              </th>
            )}
            <th class="num">
              {sortButton("Count", "count")}
              <ColumnResizeHandle
                onResize={(event) => startResize(event, "count")}
              />
            </th>
            <th class="num">
              {sortButton("Avg", "avg")}
              <ColumnResizeHandle
                onResize={(event) => startResize(event, "avg")}
              />
            </th>
            {showRange && (
              <th class="num">
                {sortButton("Min", "min")}
                <ColumnResizeHandle
                  onResize={(event) => startResize(event, "min")}
                />
              </th>
            )}
            {showRange && (
              <th class="num">
                {sortButton("Max", "max")}
                <ColumnResizeHandle
                  onResize={(event) => startResize(event, "max")}
                />
              </th>
            )}
            <th class="num">
              {sortButton("Jitter", "jitter")}
              <ColumnResizeHandle
                onResize={(event) => startResize(event, "jitter")}
              />
            </th>
            <th class="num">{sortButton("Share", "share")}</th>
          </tr>
        </thead>
        <tbody>
          {topHeight > 0 && (
            <tr class="spacer" aria-hidden="true">
              <td colSpan={columnCount} style={{ height: `${topHeight}px` }} />
            </tr>
          )}
          {sortedRows.slice(start, end).map((row, index) => (
            <tr
              key={`${row.bus}-${row.label}-${start + index}`}
              title={`${row.label} · ${row.bus} · min ${row.minMs} ms · avg ${row.avgMs} ms · max ${row.maxMs} ms · jitter ${row.jitterMs} ms · len ${row.len}`}
            >
              <td class="name" title={row.label}>
                {row.label}
              </td>
              {showBus && <td>{row.bus}</td>}
              <td class="num mono">{row.count.toLocaleString()}</td>
              <td class="num mono">{row.avgMs}</td>
              {showRange && <td class="num mono">{row.minMs}</td>}
              {showRange && <td class="num mono">{row.maxMs}</td>}
              <td class="num mono">{row.jitterMs}</td>
              <td class="num mono">{row.share}</td>
            </tr>
          ))}
          {bottomHeight > 0 && (
            <tr class="spacer" aria-hidden="true">
              <td
                colSpan={columnCount}
                style={{ height: `${bottomHeight}px` }}
              />
            </tr>
          )}
        </tbody>
      </table>
    </div>
  );
}
