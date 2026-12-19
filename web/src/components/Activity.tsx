import { useLayoutEffect, useRef, useState } from "preact/hooks";
import type { WriteLine } from "../types";
import { EmptyState } from "./EmptyState";

/// Fixed row height matches `.activity li`; the Write panel can hold the
/// recent 500 lines, so only the viewport slice is rendered.
const ACTIVITY_ROW_H = 18;
const ACTIVITY_OVERSCAN = 4;

export function Activity({
  rows,
  clock,
  filtered = false,
  onFind,
}: {
  rows: WriteLine[];
  clock: (wallUs: number) => string;
  filtered?: boolean;
  onFind?: (query: string) => void;
}) {
  const scrollRef = useRef<HTMLOListElement>(null);
  const stickBottom = useRef(true);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(480);

  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const update = () => setViewport(element.clientHeight);
    update();
    const observer = new ResizeObserver(update);
    observer.observe(element);
    return () => observer.disconnect();
  }, [rows.length === 0]);

  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const max = Math.max(
      0,
      rows.length * ACTIVITY_ROW_H - element.clientHeight,
    );
    if (element.scrollTop > max) {
      element.scrollTop = max;
      stickBottom.current = true;
      setScrollTop(max);
    }
  }, [rows.length]);

  // Follow the newest line while parked at the bottom; scrolling up keeps
  // the reader's position stable as new lines arrive.
  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element || !stickBottom.current) return;
    const bottom = Math.max(0, element.scrollHeight - element.clientHeight);
    if (Math.abs(element.scrollTop - bottom) > 0.5) {
      element.scrollTop = bottom;
      setScrollTop(bottom);
    }
  }, [rows]);

  if (rows.length === 0) {
    return (
      <EmptyState
        title={filtered ? "No matching lines" : "Nothing reported yet"}
        hint={
          filtered
            ? "Try a different category or text."
            : "Command results and bus events land here."
        }
      />
    );
  }

  const total = rows.length;
  const start = Math.max(
    0,
    Math.floor(scrollTop / ACTIVITY_ROW_H) - ACTIVITY_OVERSCAN,
  );
  const end = Math.min(
    total,
    start + Math.ceil(viewport / ACTIVITY_ROW_H) + ACTIVITY_OVERSCAN * 2,
  );
  const topHeight = start * ACTIVITY_ROW_H;
  const bottomHeight = Math.max(0, (total - end) * ACTIVITY_ROW_H);

  const lineItem = (line: WriteLine, index: number) => {
    const linked =
      onFind && /0x[0-9a-f]+/i.test(line.text) ? "linked" : "";
    return (
      <li
        key={`${line.wallUs}-${index}`}
        class={`${line.kind} ${linked}`}
        title={
          linked ? "Click to find this ID in Trace" : undefined
        }
        tabIndex={linked ? 0 : undefined}
        onClick={() => {
          const id = line.text.match(/0x[0-9a-f]+/i)?.[0];
          if (id) onFind?.(`id:${id}`);
        }}
        onKeyDown={(event) => {
          if (event.key !== "Enter") return;
          const id = line.text.match(/0x[0-9a-f]+/i)?.[0];
          if (id) {
            event.preventDefault();
            onFind?.(`id:${id}`);
          }
        }}
      >
        <span class="clock">{clock(line.wallUs)}</span>
        <span class="text">{line.text}</span>
      </li>
    );
  };

  return (
    <ol
      class="activity"
      ref={scrollRef}
      onScroll={(event) => {
        const element = event.currentTarget as HTMLOListElement;
        const top = element.scrollTop;
        stickBottom.current =
          element.scrollHeight - top - element.clientHeight <= 4;
        setScrollTop(top);
      }}
    >
      {topHeight > 0 && (
        <li class="spacer" aria-hidden="true" style={{ height: `${topHeight}px` }} />
      )}
      {rows.slice(start, end).map((line, offset) =>
        lineItem(line, start + offset),
      )}
      {bottomHeight > 0 && (
        <li
          class="spacer"
          aria-hidden="true"
          style={{ height: `${bottomHeight}px` }}
        />
      )}
    </ol>
  );
}
