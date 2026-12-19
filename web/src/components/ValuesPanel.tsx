import type { ComponentChildren } from "preact";
import { useState } from "preact/hooks";
import { bandAt, bandIndex } from "../bands";
import { palette, type Theme } from "../theme";
import type { ValueRow } from "../types";
import { rowPathWithoutName } from "../signalRows";
import { ContextMenu } from "./ContextMenu";
import { EmptyState } from "./EmptyState";

interface Props {
  rows: ValueRow[];
  filtered?: boolean;
  columns?: number;
  theme: Theme;
  /// Replaces the signal empty state when no bus/project is open.
  empty?: ComponentChildren;
  /// Row drag: the `sig:` key lands before/after the target slot. `to` is the
  /// index in the full, unfiltered list.
  onMoveRow?: (key: string, to: number) => void;
  onConfigure: (row: ValueRow) => void;
  onBar: (row: ValueRow, bar: ValueRow["bar"]) => void;
  onRemove: (row: ValueRow) => void;
}

function bandColor(row: ValueRow, theme: Theme): string | undefined {
  const band = bandAt(row.bands, row.value);
  if (!band) return undefined;
  return palette(theme).monitors[Math.abs(band.color ?? 0) % palette(theme).monitors.length];
}

function ValueBarView({ row, theme }: { row: ValueRow; theme: Theme }) {
  // Bar visibility is its own switch. When a BandSet is applied the bar takes
  // its colours from it; otherwise it is a plain range fill.
  if (row.bar === "none" || !row.hasValue) return null;
  const color = row.bandSetId ? bandColor(row, theme) : "var(--accent)";
  return (
    <div class="values-bar" title="latest value in range">
      <i
        style={{
          width: `${Math.round(Math.max(0, Math.min(1, row.frac)) * 1000) / 10}%`,
          background: color,
        }}
      />
    </div>
  );
}

export function ValuesPanel({
  rows,
  filtered = false,
  columns = 1,
  theme,
  empty,
  onMoveRow,
  onConfigure,
  onBar,
  onRemove,
}: Props) {
  const sortable = !!onMoveRow && !filtered;
  const [dragKey, setDragKey] = useState<string | null>(null);
  const [drop, setDrop] = useState<{
    key: string;
    after: boolean;
  } | null>(null);
  const [menu, setMenu] = useState<{
    row: ValueRow;
    x: number;
    y: number;
  } | null>(null);

  const openMenu = (event: MouseEvent, row: ValueRow) => {
    event.preventDefault();
    setMenu({ row, x: event.clientX, y: event.clientY });
  };

  const openMenuAt = (row: ValueRow, x: number, y: number) => {
    setMenu({ row, x, y });
  };

  const sideAt = (event: DragEvent, element: HTMLElement) => {
    const rect = element.getBoundingClientRect();
    return event.clientY >= rect.top + rect.height / 2;
  };

  const dropOn = (target: ValueRow, after: boolean) => {
    const from = dragKey ? rows.findIndex((row) => row.key === dragKey) : -1;
    const over = rows.findIndex((row) => row.key === target.key);
    if (onMoveRow && dragKey && dragKey !== target.key && from >= 0 && over >= 0) {
      const to = after
        ? from < over
          ? over
          : over + 1
        : from < over
          ? over - 1
          : over;
      onMoveRow(dragKey, Math.max(0, Math.min(rows.length - 1, to)));
    }
    setDragKey(null);
    setDrop(null);
  };

  const dragProps = (row: ValueRow) => ({
    draggable: sortable,
    onDragStart: (event: DragEvent) => {
      if (!sortable) return;
      const tag = (event.target as HTMLElement).tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
        event.preventDefault();
        return;
      }
      setDragKey(row.key);
      event.dataTransfer?.setData("text/plain", row.key);
      if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
    },
    onDragOver: (event: DragEvent) => {
      if (!sortable || !dragKey) return;
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
      const after = sideAt(event, event.currentTarget as HTMLElement);
      setDrop((old) =>
        old?.key === row.key && old.after === after
          ? old
          : { key: row.key, after },
      );
    },
    onDragLeave: (event: DragEvent) => {
      const next = event.relatedTarget as Node | null;
      if (
        drop?.key === row.key &&
        (!next || !(event.currentTarget as HTMLElement).contains(next))
      ) {
        setDrop(null);
      }
    },
    onDrop: (event: DragEvent) => {
      event.preventDefault();
      dropOn(row, sideAt(event, event.currentTarget as HTMLElement));
    },
    onDragEnd: () => {
      setDragKey(null);
      setDrop(null);
    },
  });

  if (rows.length === 0) {
    if (empty) return <>{empty}</>;
    return (
      <EmptyState
        title={filtered ? "No matching signals" : "No signals yet"}
        hint={
          filtered
            ? "Try a different signal, frame, PDU, bus or unit."
            : "Add a signal to watch live, raw and scaled values."
        }
      />
    );
  }

  const dragClass = (row: ValueRow) =>
    `${
      drop?.key === row.key && dragKey !== row.key
        ? drop.after
          ? "drag-after"
          : "drag-before"
        : ""
    } ${dragKey === row.key ? "dragging" : ""}`;
  const menuIndex = menu
    ? rows.findIndex((row) => row.key === menu.row.key)
    : -1;
  const moveTitle = (direction: "up" | "down") => {
    if (filtered) return "Clear the filter to reorder rows";
    if (direction === "up" && menuIndex <= 0) return "Already the first row";
    if (direction === "down" && menuIndex >= rows.length - 1) {
      return "Already the last row";
    }
    return direction === "up"
      ? "Move this row up (Alt+↑)"
      : "Move this row down (Alt+↓)";
  };

  return (
    <>
      <div class="values-host">
        <div class={`data-list values-rows ${columns >= 2 ? "two-col" : ""}`}>
          {rows.map((row, index) => (
            <div
              class={`data-row values-row ${dragClass(row)}`}
              key={row.key}
              tabIndex={0}
              title={`${row.bus}${
                row.path ? ` · ${rowPathWithoutName(row.path, row.name)}` : ""
              } · right-click for settings${
                sortable ? " · Alt+↑/↓ reorders" : ""
              }`}
              onContextMenu={(event) => openMenu(event, row)}
              onKeyDown={(event) => {
                if (
                  event.key === "ContextMenu" ||
                  (event.shiftKey && event.key === "F10")
                ) {
                  event.preventDefault();
                  const rect = event.currentTarget.getBoundingClientRect();
                  openMenuAt(row, rect.left + 16, rect.bottom);
                  return;
                }
                if (
                  sortable &&
                  event.altKey &&
                  (event.key === "ArrowUp" || event.key === "ArrowDown")
                ) {
                  const to = event.key === "ArrowUp" ? index - 1 : index + 1;
                  if (to >= 0 && to < rows.length) {
                    event.preventDefault();
                    onMoveRow?.(row.key, to);
                  }
                }
              }}
              {...dragProps(row)}
            >
              <div class="data-name" title={row.path}>
                <strong>{row.label}</strong>
                <small>
                  {row.bus}
                  {row.path
                    ? ` · ${rowPathWithoutName(row.path, row.name)}`
                    : ""}
                </small>
              </div>
              <div
                class="data-value"
                title={row.valueText}
                style={{
                  color: row.hasValue ? bandColor(row, theme) : undefined,
                }}
              >
                {row.valueText}
                {row.unit && <em>{row.unit}</em>}
              </div>
              <div class="data-raw" title={`raw ${row.raw}`}>
                raw {row.raw}
              </div>
              <div class="data-stats">
                <span>min {row.min}</span>
                <span>max {row.max}</span>
              </div>
              <ValueBarView row={row} theme={theme} />
            </div>
          ))}
        </div>
      </div>
      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          label="Values row actions"
          items={[
            {
              label: `${menu.row.bar === "none" ? "   " : "✓ "}Show bar`,
              title: menu.row.bandSetId
                ? "Uses this row's BandSet colours"
                : "Plain range fill until a BandSet is applied",
              onSelect: () =>
                onBar(
                  menu.row,
                  menu.row.bar === "none"
                    ? menu.row.bandSetId
                      ? "bands"
                      : "range"
                    : "none",
                ),
            },
            {
              label: "Settings…",
              onSelect: () => onConfigure(menu.row),
            },
            { label: "sep-order", separator: true },
            {
              label: "Move up",
              title: moveTitle("up"),
              disabled: !sortable || menuIndex <= 0,
              onSelect: () =>
                onMoveRow?.(menu.row.key, Math.max(0, menuIndex - 1)),
            },
            {
              label: "Move down",
              title: moveTitle("down"),
              disabled: !sortable || menuIndex < 0 || menuIndex >= rows.length - 1,
              onSelect: () =>
                onMoveRow?.(
                  menu.row.key,
                  Math.min(rows.length - 1, menuIndex + 1),
                ),
            },
            { label: "sep-remove", separator: true },
            {
              label: "Remove",
              danger: true,
              onSelect: () => onRemove(menu.row),
            },
          ]}
          onClose={() => setMenu(null)}
        />
      )}
    </>
  );
}

/// The band index holding `value`, shared by tests and the row colour.
export function valueBand(value: number, bands: ValueRow["bands"]): number {
  return bandIndex(bands, value) ?? 0;
}
