import { Fragment } from "preact";
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "preact/hooks";
import type { ComponentChildren } from "preact";
import type { Message, MessageSignal } from "../types";
import { copyText } from "../clipboard";
import { ContextMenu } from "./ContextMenu";
import {
  ColumnResizeHandle,
  useColumnWidths,
  type ColumnWidthDef,
} from "../tableColumns";
import {
  MESSAGE_SIGNAL_FILTER_MIN,
  MESSAGE_SIGNAL_INITIAL_ROWS,
  messageSignalRows,
} from "../messageSignals";

/// Bus and Cycle keep the page readable at a glance; Name carries the frame
/// name and Data absorbs the remaining width. All but Data can be dragged.
const MESSAGE_COLUMNS: ColumnWidthDef[] = [
  { id: "bus", width: 46, min: 36, max: 120 },
  { id: "id", width: 70, min: 60, max: 140 },
  { id: "name", width: 180, min: 90, max: 420 },
  { id: "cycle", width: 80, min: 60, max: 140 },
  { id: "data", width: 0, min: 0, max: 0, flex: true },
];

const MESSAGE_COLUMNS_KEY = "roxy-can-web.message-columns";

/// Fixed pixel heights of the three row kinds. They match the table CSS so
/// the virtual spacer rows line up instead of drifting after a few screens.
const MESSAGE_ROW_H = 21;
const MESSAGE_SIGNAL_ROW_H = 19;
const MESSAGE_SIGNAL_TOOLS_H = 24;
const MESSAGE_OVERSCAN = 2;

/// Vertical space one message owns, including the decoded signal rows when
/// it is expanded. Signal filters and "show all" change this, so the offset
/// table is rebuilt when either changes.
export function messageBlockHeight(
  message: Message,
  query: string,
  showAll: boolean,
): number {
  const signals = message.signals ?? [];
  if (signals.length === 0) return MESSAGE_ROW_H;
  const view = messageSignalRows(signals, query, showAll);
  const tools = view.total > MESSAGE_SIGNAL_FILTER_MIN ? MESSAGE_SIGNAL_TOOLS_H : 0;
  const rows = Math.max(1, view.visible.length);
  return MESSAGE_ROW_H + tools + rows * MESSAGE_SIGNAL_ROW_H;
}

/// First block whose bottom edge is past `y`.
export function messageIndexAt(offsets: number[], y: number): number {
  let lo = 0;
  let hi = Math.max(0, offsets.length - 1);
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (offsets[mid + 1] <= y) lo = mid + 1;
    else hi = mid;
  }
  return Math.min(lo, Math.max(0, offsets.length - 1));
}

type MessageSortKey = "bus" | "id" | "name" | "cycle";

function compareMessages(a: Message, b: Message, key: MessageSortKey): number {
  switch (key) {
    case "bus":
      return a.busName.localeCompare(b.busName);
    case "id":
      return a.id - b.id;
    case "name":
      return a.name.localeCompare(b.name);
    case "cycle":
      return a.cycleMs - b.cycleMs;
  }
}

function hexId(message: Message): string {
  const width = message.extended ? 8 : 3;
  return `0x${message.id.toString(16).toUpperCase().padStart(width, "0")}`;
}

export function MessageTable({
  rows,
  filtered = false,
  onExpand,
  empty,
  columnWidths,
  onColumnWidthsChange,
  onShowInTrace,
  onAddSignals,
  onAddSignal,
  onTriggerMessage,
}: {
  rows: Message[];
  filtered?: boolean;
  onExpand?: (key: string, on: boolean) => void;
  empty?: ComponentChildren;
  onShowInTrace?: (message: Message) => void;
  onAddSignals?: (
    message: Message,
    target: "chart" | "values" | "state",
  ) => void;
  onAddSignal?: (
    message: Message,
    signal: MessageSignal,
    target: "chart" | "values" | "state",
  ) => void;
  onTriggerMessage?: (message: Message) => void;
  /// Widths from the project workspace; localStorage is only the fallback.
  columnWidths?: unknown;
  onColumnWidthsChange?: (widths: Record<string, number>) => void;
}) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(480);
  const [showBus, setShowBus] = useState(true);
  const { widths, startResize } = useColumnWidths(
    MESSAGE_COLUMNS_KEY,
    MESSAGE_COLUMNS,
    { widths: columnWidths, onChange: onColumnWidthsChange },
  );
  const [sort, setSort] = useState<{
    key: MessageSortKey;
    dir: "asc" | "desc";
    order: string[];
  } | null>(null);
  const [signalQueries, setSignalQueries] = useState<Record<string, string>>(
    {},
  );
  const [showAllSignals, setShowAllSignals] = useState<Record<string, boolean>>(
    {},
  );
  const [menu, setMenu] = useState<{
    x: number;
    y: number;
    message: Message;
  } | null>(null);
  const [signalMenu, setSignalMenu] = useState<{
    x: number;
    y: number;
    message: Message;
    signal: MessageSignal;
  } | null>(null);
  const [copyNotice, setCopyNotice] = useState("");
  const copyRow = (message: Message) => {
    void copyText(
      [
        message.busName,
        message.addr || hexId(message),
        message.name,
        message.cycleMs.toFixed(1),
        message.data,
      ].join("\t"),
    ).then((ok) => setCopyNotice(ok ? "Row copied" : "Clipboard unavailable"));
  };
  const sortKey = sort?.key ?? null;
  const sortDir = sort?.dir ?? "asc";
  const sortedRows = useMemo(() => {
    if (!sort) return rows;
    const byKey = new Map(rows.map((row) => [row.key, row]));
    const ordered = sort.order
      .map((key) => byKey.get(key))
      .filter((row): row is Message => !!row);
    const seen = new Set(sort.order);
    const fresh = rows.filter((row) => !seen.has(row.key));
    // New arrivals stay on top; the clicked order is a stable snapshot.
    return [...fresh, ...ordered];
  }, [rows, sort]);
  const { heights, offsets, totalHeight } = useMemo(() => {
    const nextHeights = sortedRows.map((message) =>
      messageBlockHeight(
        message,
        signalQueries[message.key] ?? "",
        showAllSignals[message.key] ?? false,
      ),
    );
    const nextOffsets = new Array<number>(nextHeights.length + 1);
    nextOffsets[0] = 0;
    for (let i = 0; i < nextHeights.length; i += 1) {
      nextOffsets[i + 1] = nextOffsets[i] + nextHeights[i];
    }
    return {
      heights: nextHeights,
      offsets: nextOffsets,
      totalHeight: nextOffsets[nextOffsets.length - 1],
    };
  }, [sortedRows, signalQueries, showAllSignals]);
  const messageOrder = (key: MessageSortKey, dir: "asc" | "desc") => {
    const sign = dir === "asc" ? 1 : -1;
    return [...rows]
      .sort((a, b) => sign * compareMessages(a, b, key))
      .map((row) => row.key);
  };
  const cycleSort = (key: MessageSortKey) => {
    setSort((old) => {
      if (!old || old.key !== key) {
        return { key, dir: "asc", order: messageOrder(key, "asc") };
      }
      if (old.dir === "asc") {
        return { key, dir: "desc", order: messageOrder(key, "desc") };
      }
      return null;
    });
  };
  const sortButton = (label: string, key: MessageSortKey) => (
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
    const update = () => setShowBus(element.clientWidth >= 480);
    update();
    const observer = new ResizeObserver(update);
    observer.observe(element);
    return () => observer.disconnect();
  }, [rows.length]);
  useEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const measure = () => setViewport(element.clientHeight);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [rows.length]);
  useEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const max = Math.max(0, totalHeight - element.clientHeight);
    if (element.scrollTop > max) {
      element.scrollTop = max;
      setScrollTop(max);
    }
  }, [totalHeight]);
  if (rows.length === 0) {
    if (empty && !filtered) return <>{empty}</>;
    return (
      <div class="empty">
        <strong>
          {filtered ? "No matching messages" : "No messages yet"}
        </strong>
        <span>
          {filtered
            ? "Adjust or clear the bus, name or id filter."
            : "Start a measurement or open a log to see traffic."}
        </span>
      </div>
    );
  }

  const firstVisible = Math.min(
    heights.length - 1,
    messageIndexAt(offsets, scrollTop),
  );
  const start = Math.max(0, firstVisible - MESSAGE_OVERSCAN);
  const limit = scrollTop + viewport + MESSAGE_ROW_H * MESSAGE_OVERSCAN * 2;
  let end = start;
  while (end < heights.length && offsets[end] < limit) end += 1;
  end = Math.min(heights.length, Math.max(end, start + 1));
  const topHeight = offsets[start];
  const bottomHeight = totalHeight - offsets[end];

  const toggle = (message: Message) => {
    if (message.signalCount === 0) return;
    onExpand?.(message.key, (message.signals?.length ?? 0) === 0);
  };

  const setSignalQuery = (message: Message, value: string) => {
    setSignalQueries((old) => ({ ...old, [message.key]: value }));
    setShowAllSignals((old) =>
      old[message.key] ? { ...old, [message.key]: false } : old,
    );
  };

  const renderSignalRows = (message: Message) => {
    const signals = message.signals ?? [];
    if (signals.length === 0) {
      return (
        <tr class="message-signal-row" key={`${message.key}:loading`}>
          <td colSpan={showBus ? 5 : 4} class="message-signal-empty">
            Loading signals…
          </td>
        </tr>
      );
    }
    const query = signalQueries[message.key] ?? "";
    const showAll = showAllSignals[message.key] ?? false;
    const view = messageSignalRows(signals, query, showAll);
    const filtered = query.trim() !== "";
    const canShowAll = view.hidden > 0;
    const canCollapse = showAll && view.matches > MESSAGE_SIGNAL_INITIAL_ROWS;
    const colSpan = showBus ? 5 : 4;
    return (
      <>
        {view.total > MESSAGE_SIGNAL_FILTER_MIN && (
          <tr class="message-signal-row message-signal-tools">
            <td colSpan={colSpan}>
              <div class="message-signal-filter">
                <input
                  type="search"
                  class="message-signal-filter-input"
                  value={query}
                  placeholder={`Filter ${view.total} signals…`}
                  aria-label={`Filter signals in ${message.name || message.addr || hexId(message)}`}
                  onInput={(event) =>
                    setSignalQuery(
                      message,
                      (event.target as HTMLInputElement).value,
                    )
                  }
                  onKeyDown={(event) => {
                    if (event.key !== "Escape") return;
                    event.stopPropagation();
                    setSignalQuery(message, "");
                  }}
                />
                <span class="message-signal-filter-count">
                  {view.visible.length} / {view.total}
                </span>
                {(canShowAll || canCollapse) && (
                  <button
                    type="button"
                    class="message-signal-more"
                    onClick={() =>
                      setShowAllSignals((old) => ({
                        ...old,
                        [message.key]: !old[message.key],
                      }))
                    }
                  >
                    {canCollapse
                      ? `Show first ${MESSAGE_SIGNAL_INITIAL_ROWS}`
                      : `Show all ${view.matches} ${filtered ? "matches" : "signals"}`}
                  </button>
                )}
              </div>
            </td>
          </tr>
        )}
        {view.visible.length === 0 ? (
          <tr class="message-signal-row" key={`${message.key}:no-match`}>
            <td colSpan={colSpan} class="message-signal-empty">
              No signals match “{query.trim()}”.
            </td>
          </tr>
        ) : (
          view.visible.map((signal, index) => (
            <tr
              class="message-signal-row message-signal-value-row"
              key={`${message.key}:${signal.name}:${index}`}
              title="Right-click to add this signal to the chart, Values or State"
              onContextMenu={(event) => {
                event.preventDefault();
                event.stopPropagation();
                setMenu(null);
                setSignalMenu({
                  x: Math.min(event.clientX, window.innerWidth - 220),
                  y: Math.min(event.clientY, window.innerHeight - 180),
                  message,
                  signal,
                });
              }}
            >
              {showBus && <td />}
              <td />
              <td class="name message-signal-name">
                <span>↳ {signal.name}</span>
              </td>
              <td
                class="num mono message-signal-value"
                title={`raw ${signal.raw}`}
              >
                {signal.value}
              </td>
              <td class="mono data message-signal-unit">
                {signal.unit && <em>{signal.unit}</em>}
                {signal.label && <small>{signal.label}</small>}
              </td>
            </tr>
          ))
        )}
      </>
    );
  };

  return (
    <div
      class="table-scroll"
      ref={(element) => {
        wrapRef.current = element;
        scrollRef.current = element;
      }}
      onScroll={(event) => {
        setScrollTop((event.currentTarget as HTMLDivElement).scrollTop);
      }}
    >
      {copyNotice && (
        <div class="copy-note message-copy-note" role="status">
          {copyNotice}
        </div>
      )}
      <table class="data-table message-table">
        <colgroup>
          {showBus && <col style={{ width: `${widths.bus}px` }} />}
          <col style={{ width: `${widths.id}px` }} />
          <col style={{ width: `${widths.name}px` }} />
          <col style={{ width: `${widths.cycle}px` }} />
          <col />
        </colgroup>
        <thead>
          <tr>
            {showBus && (
              <th>
                {sortButton("Bus", "bus")}
                <ColumnResizeHandle
                  onResize={(event) => startResize(event, "bus")}
                />
              </th>
            )}
            <th>
              {sortButton("ID", "id")}
              <ColumnResizeHandle
                onResize={(event) => startResize(event, "id")}
              />
            </th>
            <th>
              {sortButton("Name", "name")}
              <ColumnResizeHandle
                onResize={(event) => startResize(event, "name")}
              />
            </th>
            <th class="num">
              {sortButton("Cycle", "cycle")}
              <ColumnResizeHandle
                onResize={(event) => startResize(event, "cycle")}
              />
            </th>
            <th class="num" title="Raw payload on a message row; decoded values on its signal rows">Data</th>
          </tr>
        </thead>
        <tbody>
          {topHeight > 0 && (
            <tr class="spacer" aria-hidden="true">
              <td
                colSpan={showBus ? 5 : 4}
                style={{ height: `${topHeight}px` }}
              />
            </tr>
          )}
          {sortedRows.slice(start, end).map((message) => {
            const open = (message.signals?.length ?? 0) > 0;
            const expandable = message.signalCount > 0;
            return (
              <Fragment key={message.key}>
                <tr
                  class={`message-row ${expandable ? "expandable" : ""}`}
                  title={
                    expandable
                      ? open
                        ? "Click to hide decoded signals"
                        : "Click to show decoded signals"
                      : "No decoded signals for this message"
                  }
                  onClick={() => toggle(message)}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    setSignalMenu(null);
                    setMenu({
                      x: Math.min(event.clientX, window.innerWidth - 200),
                      y: Math.min(event.clientY, window.innerHeight - 220),
                      message,
                    });
                  }}
                >
                  {showBus && <td>{message.busName}</td>}
                  <td class="mono">{message.addr || hexId(message)}</td>
                  <td class="name" title={message.name}>
                    {expandable ? (
                      <button
                        type="button"
                        class="msg-expand"
                        aria-expanded={open}
                        title={
                          open ? "Hide decoded signals" : "Show decoded signals"
                        }
                        onClick={(event) => {
                          event.stopPropagation();
                          toggle(message);
                        }}
                      >
                        {open ? "▾" : "▸"}
                      </button>
                    ) : (
                      <span class="msg-expand-space" />
                    )}
                    <span class="msg-name">
                      {message.name || <span class="dash">—</span>}
                    </span>
                    {message.e2e && (
                      <span
                        class={`e2e-tag ${
                          message.e2e.repeats + message.e2e.jumps > 0 ||
                          message.e2e.crcFail > 0
                            ? "bad"
                            : ""
                        }`}
                        title={[
                          `E2E Profile ${message.e2e.profile}${
                            message.e2e.dataId != null
                              ? `, Data ID ${message.e2e.dataId}`
                              : ""
                          }`,
                          `Counter ${message.e2e.counter ?? "—"} · repeats ${message.e2e.repeats} · gaps ${message.e2e.gaps} · jumps ${message.e2e.jumps}`,
                          message.e2e.crcChecked > 0
                            ? `CRC ${message.e2e.crcOk ? "OK" : "FAIL"} · ${message.e2e.crcFail}/${message.e2e.crcChecked} failed`
                            : "CRC position/profile not configured",
                          "Counter continuity and CRC check; authentication keys are not used.",
                        ].join("\n")}
                      >
                        E2E P{message.e2e.profile}
                        {message.e2e.crcChecked > 0 &&
                          (message.e2e.crcOk ? " ✓" : " ✗")}
                      </span>
                    )}
                  </td>
                  <td class="num mono">
                    {message.cycleMs > 0
                      ? `${message.cycleMs.toFixed(1)} ms`
                      : "event"}
                  </td>
                  <td class="num mono data" title={message.data}>
                    {message.data || <span class="dash">—</span>}
                  </td>
                </tr>
                {open &&
                  message.signalCount > 0 &&
                  renderSignalRows(message)}
              </Fragment>
            );
          })}
          {bottomHeight > 0 && (
            <tr class="spacer" aria-hidden="true">
              <td
                colSpan={showBus ? 5 : 4}
                style={{ height: `${bottomHeight}px` }}
              />
            </tr>
          )}
        </tbody>
      </table>
      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          label={`Message actions for ${menu.message.name || menu.message.addr}`}
          items={[
            {
              label: "Show in Trace",
              disabled: !onShowInTrace,
              onSelect: () => onShowInTrace?.(menu.message),
            },
            {
              label: "Add signals to chart",
              disabled: !onAddSignals || menu.message.signalCount === 0,
              onSelect: () => onAddSignals?.(menu.message, "chart"),
            },
            {
              label: "Add signals to Values",
              disabled: !onAddSignals || menu.message.signalCount === 0,
              onSelect: () => onAddSignals?.(menu.message, "values"),
            },
            {
              label: "Add signals to State",
              disabled: !onAddSignals || menu.message.signalCount === 0,
              onSelect: () => onAddSignals?.(menu.message, "state"),
            },
            {
              label: "Trigger on this message",
              disabled: !onTriggerMessage,
              onSelect: () => onTriggerMessage?.(menu.message),
            },
            {
              label: "Copy row",
              onSelect: () => copyRow(menu.message),
            },
          ]}
          onClose={() => setMenu(null)}
        />
      )}
      {signalMenu && (
        <ContextMenu
          x={signalMenu.x}
          y={signalMenu.y}
          label={`Signal actions for ${signalMenu.signal.name}`}
          items={[
            {
              label: "Add to chart",
              disabled: !onAddSignal,
              onSelect: () =>
                onAddSignal?.(signalMenu.message, signalMenu.signal, "chart"),
            },
            {
              label: "Add to Values",
              disabled: !onAddSignal,
              onSelect: () =>
                onAddSignal?.(signalMenu.message, signalMenu.signal, "values"),
            },
            {
              label: "Add to State",
              disabled: !onAddSignal,
              onSelect: () =>
                onAddSignal?.(signalMenu.message, signalMenu.signal, "state"),
            },
          ]}
          onClose={() => setSignalMenu(null)}
        />
      )}
    </div>
  );
}
