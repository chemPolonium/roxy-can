import type { ComponentChildren } from "preact";
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "preact/hooks";
import type { Frame } from "../types";
import { copyText } from "../clipboard";
import { UiIcon } from "./icons";
import { ContextMenu } from "./ContextMenu";
import {
  columnWidth,
  fittingTraceColumns,
  TRACE_COLUMNS,
  type TraceColumnId,
  type TraceColumnPrefs,
} from "../traceLayout";

const ROW_H = 21;
const OVERSCAN = 8;
/// New rows arrive at the head every 100 ms. Only a live feed prepends this
/// many, so the anchor search does not need to scan the whole 50k buffer.
const ANCHOR_SCAN = 10_000;

interface Mark {
  key: string;
  tUs: number;
}

function hexId(frame: Frame): string {
  const width = frame.extended ? 8 : 3;
  return `0x${frame.id.toString(16).toUpperCase().padStart(width, "0")}`;
}

/// Trace rows are immutable once received and the array keeps the same
/// objects across polls. Caching by object identity means a sorted 50k table
/// only builds keys for the few frames that actually arrived this poll.
const frameKeys = new WeakMap<Frame, string>();

function frameKey(frame: Frame): string {
  const cached = frameKeys.get(frame);
  if (cached !== undefined) return cached;
  const key = `${frame.tUs}:${frame.bus}:${frame.kind}:${frame.id}:${frame.data}`;
  frameKeys.set(frame, key);
  return key;
}

/// Newest-first traces: how many rows sit above the last frame the reader
/// saw. Binary search keeps a scrolled-away table cheap at 50k rows.
export function rowsAtOrBefore(rows: Frame[], tUs: number): number {
  let lo = 0;
  let hi = rows.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (rows[mid].tUs > tUs) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

function rowText(frame: Frame): string {
  return [
    (frame.tUs / 1e6).toFixed(6),
    frame.busName,
    frame.addr || hexId(frame),
    frame.name,
    frame.dir,
    String(frame.len),
    frame.data,
  ].join("\t");
}

type SortKey = "time" | "bus" | "id" | "name" | "dir" | "len";
type SortDir = "asc" | "desc";

function compareFrames(a: Frame, b: Frame, key: SortKey): number {
  switch (key) {
    case "time":
      return a.tUs - b.tUs;
    case "bus":
      return a.busName.localeCompare(b.busName);
    case "id":
      return a.kind === "eth" || b.kind === "eth"
        ? a.addr.localeCompare(b.addr)
        : a.id - b.id;
    case "name":
      return a.name.localeCompare(b.name);
    case "dir":
      return a.dir.localeCompare(b.dir);
    case "len":
      return a.len - b.len;
  }
}

function deltaText(a: number, b: number): string {
  const us = Math.abs(a - b);
  if (us < 1_000) return `${us} µs`;
  if (us < 1_000_000) return `${(us / 1_000).toFixed(3)} ms`;
  return `${(us / 1e6).toFixed(6)} s`;
}

function TraceRow({
  frame,
  visible,
  selected,
  cursorA,
  cursorB,
  onSelect,
  onMenu,
}: {
  frame: Frame;
  visible: TraceColumnId[];
  selected: boolean;
  cursorA: boolean;
  cursorB: boolean;
  onSelect: () => void;
  onMenu: (event: MouseEvent) => void;
}) {
  const classes = [
    selected ? "selected" : "",
    cursorA ? "cursor-a" : "",
    cursorB ? "cursor-b" : "",
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <tr
      class={classes}
      title="Click to select · right-click for cursors and analysis"
      onClick={onSelect}
      onContextMenu={onMenu}
    >
      {visible.map((id) => {
        switch (id) {
          case "time":
            return (
              <td key={id} class="num mono">
                {(frame.tUs / 1e6).toFixed(6)}
              </td>
            );
          case "bus":
            return <td key={id}>{frame.busName}</td>;
          case "id":
            return (
              <td key={id} class="mono">
                {frame.addr || hexId(frame)}
                {frame.fd && (
                  <span class="badge">{frame.brs ? "FD·B" : "FD"}</span>
                )}
              </td>
            );
          case "name":
            return (
              <td key={id} class="name" title={frame.name}>
                {frame.name || <span class="dash">—</span>}
              </td>
            );
          case "dir":
            return (
              <td key={id} class={frame.dir === "Tx" ? "tx" : "rx"}>
                {frame.dir}
              </td>
            );
          case "len":
            return (
              <td key={id} class="num mono">
                {frame.len}
              </td>
            );
          case "data":
            return (
              <td key={id} class="mono data" title={frame.data}>
                {frame.data || <span class="dash">—</span>}
              </td>
            );
        }
      })}
    </tr>
  );
}

/// Fixed-row-height virtualization: the table keeps its column layout and
/// sticky header, only the tbody window is in the DOM, and two spacer rows
/// carry the unrendered height. Five thousand rows cost about thirty nodes.
export interface TraceJump {
  tUs: number;
  nonce: number;
}

export function TraceTable({
  rows,
  filterKey,
  columns,
  onColumnsChange,
  jump,
  onJumpDone,
  leading,
  meta,
  actions,
  trailing,
  empty,
  filtered = false,
  onQuery,
  onChartCursor,
  onSetChartCursor,
  onAddToChart,
  onAddToValues,
  onShowTime,
  onTrigger,
  scrollToTopRef,
  onAtTopChange,
  onNewCountChange,
}: {
  rows: Frame[];
  /// Changes only when the filter expression changes, so a filtered view can
  /// keep its selected row and on-screen frame instead of jumping.
  filterKey?: string;
  columns: TraceColumnPrefs;
  onColumnsChange: (next: TraceColumnPrefs) => void;
  jump?: TraceJump | null;
  onJumpDone?: () => void;
  /// View switch rendered at the left edge of the header.
  leading?: ComponentChildren;
  /// Right-aligned count, formatted like every other panel header.
  meta?: ComponentChildren;
  /// Header controls, sized and scrolled like every other panel header.
  actions?: ComponentChildren;
  /// Fixed far-right control (slot maximize), outside the scrolling actions.
  trailing?: ComponentChildren;
  /// Replaces the plain "No frames yet" state, e.g. with workspace actions.
  empty?: ComponentChildren;
  /// Distinguishes an empty bus from a filter that hid every frame.
  filtered?: boolean;
  onQuery?: (text: string) => void;
  onChartCursor?: (tUs: number) => void;
  onSetChartCursor?: (slot: "A" | "B", tUs: number) => void;
  onAddToChart?: (frame: Frame) => void;
  onAddToValues?: (frame: Frame) => void;
  onShowTime?: (tUs: number) => void;
  /// Arms a trigger for this row's bus/ID (CAN) or cluster/slot (FlexRay).
  onTrigger?: (frame: Frame) => void;
  /// Drives the page header's back-to-top button: the newest frames sit at
  /// scroll position 0, so the hook jumps there and focuses the table.
  scrollToTopRef?: { current: (() => void) | null };
  /// Reports whether the table is at the newest row, so the button can rest
  /// disabled until the reader scrolls away from the live edge.
  onAtTopChange?: (atTop: boolean) => void;
  /// Number of frames that arrived since the reader left the live edge; the
  /// back-to-top button shows it as a badge.
  onNewCountChange?: (count: number) => void;
}) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const scrollTopRef = useRef(0);
  const lastResizeDown = useRef<{ id: TraceColumnId; at: number } | null>(
    null,
  );
  const previousFirst = useRef<string | null>(null);
  const previousRows = useRef<Frame[] | null>(null);
  const lastFilter = useRef<string | undefined>(undefined);
  const [scrollTop, setScrollTop] = useState(0);
  const topNewest = useRef(0);
  const [newCount, setNewCount] = useState(0);
  const [viewport, setViewport] = useState(480);
  const [available, setAvailable] = useState(0);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [copyNotice, setCopyNotice] = useState("");
  const [cursorA, setCursorA] = useState<Mark | null>(null);
  const [cursorB, setCursorB] = useState<Mark | null>(null);
  const [menu, setMenu] = useState<{
    x: number;
    y: number;
    frame: Frame;
  } | null>(null);
  const [sort, setSort] = useState<{
    key: SortKey;
    dir: SortDir;
    order: string[];
  } | null>(null);
  const sortKey = sort?.key ?? null;
  const sortDir = sort?.dir ?? "asc";
  const sortedRows = useMemo(() => {
    if (!sort) return rows;
    const byKey = new Map(rows.map((frame) => [frameKey(frame), frame]));
    const ordered = sort.order
      .map((key) => byKey.get(key))
      .filter((frame): frame is Frame => !!frame);
    const seen = new Set(sort.order);
    const fresh = rows.filter((frame) => !seen.has(frameKey(frame)));
    // New arrivals stay on top; the clicked order is a stable snapshot.
    return [...fresh, ...ordered];
  }, [rows, sort]);
  const total = sortedRows.length;
  const visible = useMemo(
    () => fittingTraceColumns(columns, available),
    [columns, available],
  );

  // The header's back-to-top button is disabled while the newest row is
  // already in view; this keeps the page header in sync with the scroll.
  useEffect(() => {
    onAtTopChange?.(scrollTop <= 0);
  }, [scrollTop, onAtTopChange]);

  // Remember the newest frame while the reader is at the live edge. Once they
  // scroll away, frames above that timestamp are the ones they have not seen.
  useEffect(() => {
    if (scrollTop <= 0 && rows.length > 0) {
      topNewest.current = rows[0].tUs;
    }
  }, [scrollTop, rows]);

  useEffect(() => {
    if (sortKey || scrollTop <= 0 || topNewest.current <= 0) {
      setNewCount(0);
      return;
    }
    setNewCount(rowsAtOrBefore(rows, topNewest.current));
  }, [rows, scrollTop, sortKey]);

  useEffect(() => {
    onNewCountChange?.(newCount);
  }, [newCount, onNewCountChange]);

  useEffect(() => {
    if (!scrollToTopRef) return;
    scrollToTopRef.current = () => {
      const element = scrollRef.current;
      if (!element) return;
      element.scrollTop = 0;
      scrollTopRef.current = 0;
      setScrollTop(0);
      element.focus();
    };
    return () => {
      scrollToTopRef.current = null;
    };
  }, [scrollToTopRef]);

  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const update = () => setAvailable(element.clientWidth);
    update();
    const observer = new ResizeObserver(update);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  // A one-off jump from the go-to-time box or a palette command: park the
  // nearest frame about a third of the way down instead of at the very top.
  useEffect(() => {
    const element = scrollRef.current;
    if (!jump || !element || sortedRows.length === 0) return;
    let best = 0;
    let bestDelta = Number.POSITIVE_INFINITY;
    for (let i = 0; i < sortedRows.length; i += 1) {
      const delta = Math.abs(sortedRows[i].tUs - jump.tUs);
      if (delta < bestDelta) {
        bestDelta = delta;
        best = i;
      }
    }
    const header = element.querySelector("thead")?.clientHeight ?? 0;
    const top = Math.max(
      0,
      best * ROW_H - header - (element.clientHeight - header) / 3,
    );
    element.scrollTop = top;
    scrollTopRef.current = top;
    setScrollTop(top);
    setSelectedKey(frameKey(sortedRows[best]));
    scrollRef.current?.focus();
    // Consume the jump so a later filter change (which remounts the table)
    // does not scroll back to the old target.
    onJumpDone?.();
    // sortedRows is replaced on every poll; the jump itself drives this.
  }, [jump]);

  // A new sort starts at the top; keeping a raw pixel offset would land in
  // the middle of an unrelated order.
  useLayoutEffect(() => {
    const element = scrollRef.current;
    previousFirst.current = null;
    if (!element) return;
    element.scrollTop = 0;
    scrollTopRef.current = 0;
    setScrollTop(0);
  }, [sortKey, sortDir]);

  // New rows are prepended. A reader who scrolled down to inspect an older
  // frame must not be pushed away by that insertion: keep the same frame at
  // the same viewport offset, while a reader at the live edge stays at 0.
  // Sorted views are exempt: their order changes with every arrival.
  useLayoutEffect(() => {
    const element = scrollRef.current;
    const first = sortedRows.length > 0 ? frameKey(sortedRows[0]) : null;
    const previous = previousFirst.current;
    previousFirst.current = first;
    if (sortKey || !element || !previous || first === previous) return;
    const limit = Math.min(sortedRows.length, ANCHOR_SCAN);
    let prepended = 0;
    for (let i = 1; i < limit; i += 1) {
      if (frameKey(sortedRows[i]) === previous) {
        prepended = i;
        break;
      }
    }
    if (prepended === 0) return;
    if (scrollTopRef.current <= 2) {
      element.scrollTop = 0;
      scrollTopRef.current = 0;
      setScrollTop(0);
      return;
    }
    const next = scrollTopRef.current + prepended * ROW_H;
    element.scrollTop = next;
    scrollTopRef.current = next;
    setScrollTop(next);
  }, [sortedRows, sortKey]);

  useEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const measure = () => setViewport(element.clientHeight);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  // A clear, a tighter filter or a shorter buffer can leave the scroll
  // position past the end; pull it back instead of showing a blank body.
  useEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const max = Math.max(0, total * ROW_H - element.clientHeight);
    if (element.scrollTop > max) {
      element.scrollTop = max;
      scrollTopRef.current = max;
      setScrollTop(max);
    }
  }, [total]);

  // A filter edit replaces the row set under a fixed scroll offset. Keep the
  // selected frame in view when it still matches, otherwise the frame that
  // was at the top; when neither matches, show the filtered set from its
  // head. Live arrivals leave `filterKey` unchanged and are handled by the
  // prepend anchor above.
  useLayoutEffect(() => {
    const previous = previousRows.current;
    previousRows.current = rows;
    const element = scrollRef.current;
    if (filterKey === undefined || lastFilter.current === filterKey) return;
    const first = lastFilter.current === undefined;
    lastFilter.current = filterKey;
    if (first || !element || !previous || previous.length === 0) return;
    if (sortedRows.length === 0) {
      element.scrollTop = 0;
      scrollTopRef.current = 0;
      setScrollTop(0);
      return;
    }
    const header = element.querySelector("thead")?.clientHeight ?? 0;
    const top = scrollTopRef.current;
    const firstVisible = Math.max(0, Math.floor((top - header) / ROW_H));
    const selected =
      selectedKey == null
        ? -1
        : previous.findIndex((frame) => frameKey(frame) === selectedKey);
    const topIndex = Math.min(firstVisible, previous.length - 1);
    // A selected row wins even when it sits just outside the viewport; if it
    // no longer matches, fall back to whatever was at the top.
    const candidates =
      selected >= 0 && selected !== topIndex
        ? [selected, topIndex]
        : [topIndex];
    let anchorIndex = -1;
    let at = -1;
    for (const index of candidates) {
      const anchor = previous[index];
      if (!anchor) continue;
      const found = sortedRows.findIndex(
        (frame) => frameKey(frame) === frameKey(anchor),
      );
      if (found >= 0) {
        anchorIndex = index;
        at = found;
        break;
      }
    }
    if (at < 0 || anchorIndex < 0) {
      element.scrollTop = 0;
      scrollTopRef.current = 0;
      setScrollTop(0);
      return;
    }
    const offset = top - (header + anchorIndex * ROW_H);
    const next = Math.max(0, header + at * ROW_H + offset);
    element.scrollTop = next;
    scrollTopRef.current = next;
    setScrollTop(next);
  }, [rows, filterKey, sortedRows, selectedKey]);

  const selectedIndex =
    selectedKey == null
      ? -1
      : sortedRows.findIndex((frame) => frameKey(frame) === selectedKey);
  const selectedFrame = selectedIndex >= 0 ? sortedRows[selectedIndex] : null;
  const mark = (frame: Frame): Mark => ({
    key: frameKey(frame),
    tUs: frame.tUs,
  });
  const head = (
    <div class="panel-head dock-head">
      {leading}
      <span class="dock-head-spacer" />
      {meta && <span class="meta">{meta}</span>}
      {actions && <div class="dock-head-actions">{actions}</div>}
      {trailing}
    </div>
  );

  const moveSelection = (delta: number) => {
    if (sortedRows.length === 0) return;
    let next: number;
    if (selectedIndex < 0) {
      next = delta > 0 ? 0 : sortedRows.length - 1;
    } else {
      next = Math.min(
        sortedRows.length - 1,
        Math.max(0, selectedIndex + delta),
      );
    }
    const frame = sortedRows[next];
    if (!frame) return;
    setSelectedKey(frameKey(frame));
    const element = scrollRef.current;
    if (!element) return;
    const top = next * ROW_H;
    const header = element.querySelector("thead")?.clientHeight ?? 0;
    if (top < element.scrollTop + header) {
      element.scrollTop = Math.max(0, top - header);
    } else if (top + ROW_H > element.scrollTop + element.clientHeight) {
      element.scrollTop = top + ROW_H - element.clientHeight + header;
    }
    scrollTopRef.current = element.scrollTop;
    setScrollTop(element.scrollTop);
  };

  if (total === 0) {
    return (
      <>
        {head}
        {empty ?? (
          <div class="empty">
            <strong>{filtered ? "No matching frames" : "No frames yet"}</strong>
            <span>
              {filtered
                ? "Adjust or clear the filter to see more frames."
                : "Start a measurement or open a log to see traffic."}
            </span>
          </div>
        )}
      </>
    );
  }

  const start = Math.max(0, Math.floor(scrollTop / ROW_H) - OVERSCAN);
  const end = Math.min(
    total,
    start + Math.ceil(viewport / ROW_H) + OVERSCAN * 2,
  );
  const topHeight = start * ROW_H;
  const bottomHeight = Math.max(0, (total - end) * ROW_H);
  const frameOrder = (key: SortKey, dir: SortDir) => {
    const sign = dir === "asc" ? 1 : -1;
    return [...rows]
      .sort((a, b) => sign * compareFrames(a, b, key))
      .map(frameKey);
  };
  const cycleSort = (key: SortKey) => {
    setSort((old) => {
      if (!old || old.key !== key) {
        return { key, dir: "asc", order: frameOrder(key, "asc") };
      }
      if (old.dir === "asc") {
        return { key, dir: "desc", order: frameOrder(key, "desc") };
      }
      return null;
    });
  };
  const copyRow = (frame: Frame) => {
    void copyText(rowText(frame)).then((ok) =>
      setCopyNotice(ok ? "Row copied" : "Clipboard unavailable"),
    );
  };
  const sortButton = (label: string, key: SortKey) => (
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

  const startResize = (event: PointerEvent, id: TraceColumnId) => {
    event.preventDefault();
    event.stopPropagation();
    const def = TRACE_COLUMNS.find((column) => column.id === id);
    const now = performance.now();
    // A second press on the same boundary restores that column's default
    // width instead of starting another drag.
    if (lastResizeDown.current?.id === id && now - lastResizeDown.current.at < 500) {
      lastResizeDown.current = null;
      if (def) {
        onColumnsChange({
          ...columns,
          widths: { ...columns.widths, [id]: def.width },
        });
      }
      return;
    }
    lastResizeDown.current = { id, at: now };
    const startX = event.clientX;
    const startWidth = columnWidth(columns, id);
    const move = (moveEvent: PointerEvent) => {
      const width = Math.min(
        def?.max ?? 420,
        Math.max(def?.min ?? 40, startWidth + moveEvent.clientX - startX),
      );
      onColumnsChange({
        ...columns,
        widths: { ...columns.widths, [id]: width },
      });
    };
    const up = () => {
      document.body.classList.remove("col-resizing");
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    document.body.classList.add("col-resizing");
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const headerFor = (id: TraceColumnId) => {
    switch (id) {
      case "time":
        return sortButton("Time", "time");
      case "bus":
        return sortButton("Bus", "bus");
      case "id":
        return sortButton("ID", "id");
      case "name":
        return sortButton("Name", "name");
      case "dir":
        return sortButton("Dir", "dir");
      case "len":
        return sortButton("Len", "len");
      case "data":
        return "Data";
    }
  };

  return (
    <>
      {head}
      <div class="trace-body">
        <div class="trace-cursors">
          <span class="trace-selection">
            {selectedFrame
              ? `Row ${(selectedFrame.tUs / 1e6).toFixed(6)} · ↑/↓ · Ctrl+C`
              : selectedKey
                ? "Selected row is not in the current view"
                : "No row selected"}
          </span>
          {(cursorA || cursorB) && (
            <span class="trace-cursor-times">
              {cursorA && `A ${(cursorA.tUs / 1e6).toFixed(6)}`}
              {cursorA && cursorB && " · "}
              {cursorB && `B ${(cursorB.tUs / 1e6).toFixed(6)}`}
              {cursorA && cursorB &&
                ` · Δt ${deltaText(cursorA.tUs, cursorB.tUs)}`}
            </span>
          )}
          {(cursorA || cursorB) && (
            <button
              type="button"
              class="mini icon-btn"
              title="Clear both cursors"
              aria-label="Clear cursors"
              onClick={() => {
                setCursorA(null);
                setCursorB(null);
              }}
            >
              <UiIcon name="trash" />
            </button>
          )}
          <span class="spacer" />
          {copyNotice && (
            <span class="copy-note" role="status">
              {copyNotice}
            </span>
          )}
          <button
            type="button"
            class="trace-help"
            title="Click a row to select · ↑/↓ moves · Ctrl+C copies · Right-click for cursors and analysis"
            aria-label="Trace table help"
          >
            ?
          </button>
        </div>
      <div
        class="table-scroll"
        ref={scrollRef}
        tabIndex={0}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            moveSelection(event.key === "ArrowDown" ? 1 : -1);
            return;
          }
          if (
            (event.ctrlKey || event.metaKey) &&
            event.key.toLowerCase() === "c" &&
            selectedFrame
          ) {
            event.preventDefault();
            copyRow(selectedFrame);
          }
        }}
        onScroll={(event) => {
          const top = (event.currentTarget as HTMLDivElement).scrollTop;
          scrollTopRef.current = top;
          setScrollTop(top);
        }}
      >
        <table class="data-table trace-table">
          <colgroup>
            {visible.map((column) =>
              column.flex ? (
                <col key={column.id} />
              ) : (
                <col
                  key={column.id}
                  style={{ width: `${columnWidth(columns, column.id)}px` }}
                />
              ),
            )}
          </colgroup>
          <thead>
            <tr>
              {visible.map((column) => (
                <th
                  key={column.id}
                  class={
                    column.id === "time" || column.id === "len" ? "num" : ""
                  }
                >
                  {headerFor(column.id)}
                  {!column.flex && (
                    <span
                      class="col-resize"
                      title="Drag to resize · double-click to reset"
                      onPointerDown={(event) => startResize(event, column.id)}
                    />
                  )}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {topHeight > 0 && (
              <tr class="spacer" aria-hidden="true">
                <td
                  colSpan={visible.length}
                  style={{ height: `${topHeight}px` }}
                />
              </tr>
            )}
            {sortedRows.slice(start, end).map((frame, index) => {
              const key = frameKey(frame);
              return (
                <TraceRow
                  key={`${key}:${start + index}`}
                  frame={frame}
                  visible={visible.map((column) => column.id)}
                  selected={key === selectedKey}
                  cursorA={key === cursorA?.key}
                  cursorB={key === cursorB?.key}
                  onSelect={() => {
                    setSelectedKey(key);
                    scrollRef.current?.focus();
                  }}
                  onMenu={(event) => {
                    event.preventDefault();
                    setSelectedKey(key);
                    scrollRef.current?.focus();
                    setMenu({
                      x: event.clientX,
                      y: event.clientY,
                      frame,
                    });
                  }}
                />
              );
            })}
            {bottomHeight > 0 && (
              <tr class="spacer" aria-hidden="true">
                <td
                  colSpan={visible.length}
                  style={{ height: `${bottomHeight}px` }}
                />
              </tr>
            )}
          </tbody>
        </table>
      </div>
      {menu && (
        <ContextMenu
          x={Math.min(menu.x, window.innerWidth - 210)}
          y={Math.min(menu.y, window.innerHeight - 250)}
          label="Trace row actions"
          items={[
            {
              label: "Filter this ID",
              disabled: !onQuery,
              onSelect: () =>
                onQuery?.(menu.frame.addr || hexId(menu.frame)),
            },
            {
              label: "Set cursor A",
              onSelect: () => {
                setCursorA(mark(menu.frame));
                onSetChartCursor?.("A", menu.frame.tUs);
              },
            },
            {
              label: "Set cursor B",
              onSelect: () => {
                setCursorB(mark(menu.frame));
                onSetChartCursor?.("B", menu.frame.tUs);
              },
            },
            {
              label: "Place chart cursor",
              disabled: !onChartCursor,
              onSelect: () => onChartCursor?.(menu.frame.tUs),
            },
            {
              label: "Show at this time",
              disabled: !onShowTime,
              onSelect: () => onShowTime?.(menu.frame.tUs),
            },
            {
              label: "Add signals to chart",
              disabled: !onAddToChart,
              onSelect: () => onAddToChart?.(menu.frame),
            },
            {
              label: "Add frame to Values",
              disabled: !onAddToValues,
              onSelect: () => onAddToValues?.(menu.frame),
            },
            {
              label: "Trigger on this frame",
              title: "Add a trigger rule watched at this address",
              disabled: !onTrigger,
              onSelect: () => onTrigger?.(menu.frame),
            },
            {
              label: "Copy row",
              onSelect: () => copyRow(menu.frame),
            },
          ]}
          onClose={() => setMenu(null)}
        />
      )}
      </div>
    </>
  );
}
