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
  onVisible: (row: ValueRow, visible: boolean) => void;
  onConfigure: (row: ValueRow) => void;
  onLayout: (row: ValueRow, layout: ValueRow["layout"]) => void;
  onBar: (row: ValueRow, bar: ValueRow["bar"]) => void;
  onRemove: (row: ValueRow) => void;
}

function bandColor(row: ValueRow, theme: Theme): string | undefined {
  const band = bandAt(row.bands, row.value);
  if (!band) return undefined;
  return palette(theme).monitors[Math.abs(band.color ?? 0) % palette(theme).monitors.length];
}

function ValueBarView({
  row,
  theme,
  thin = false,
}: {
  row: ValueRow;
  theme: Theme;
  thin?: boolean;
}) {
  if (row.bar === "none" || !row.hasValue) return null;
  const color =
    row.bar === "bands" ? bandColor(row, theme) : "var(--accent)";
  return (
    <div class={`values-bar ${thin ? "thin" : ""}`} title="latest value in range">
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
  onVisible,
  onConfigure,
  onLayout,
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

  const tiles = rows.filter((row) => row.layout === "tile");
  const detailed = rows.filter((row) => row.layout === "row");

  const openMenu = (event: MouseEvent, row: ValueRow) => {
    event.preventDefault();
    setMenu({
      row,
      x: Math.max(8, Math.min(event.clientX, window.innerWidth - 190 - 8)),
      y: Math.max(8, Math.min(event.clientY, window.innerHeight - 380 - 8)),
    });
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

  return (
    <>
      <div class="values-host">
        {tiles.length > 0 && (
          <section class="values-section">
            <header>
              <span>Tiles</span>
              <em>{tiles.length}</em>
            </header>
            <div class={`values-tiles ${columns >= 2 ? "two-col" : ""}`}>
              {tiles.map((row) => (
                <div
                  class={`monitor-row values-tile ${row.visible ? "" : "hidden"} ${dragClass(row)}`}
                  key={row.key}
                  style={{ borderLeftColor: bandColor(row, theme) }}
                  title={`${row.bus}${
                    row.path ? ` · ${rowPathWithoutName(row.path, row.name)}` : ""
                  } · right-click for settings`}
                  onContextMenu={(event) => openMenu(event, row)}
                  {...dragProps(row)}
                >
                  <div class="monitor-main">
                    <span class="monitor-label" title={row.path}>
                      {row.label}
                      <small>
                        {row.bus}
                        {row.path
                          ? ` · ${rowPathWithoutName(row.path, row.name)}`
                          : ""}
                      </small>
                    </span>
                    <strong
                      class="monitor-value"
                      style={{ color: row.hasValue ? bandColor(row, theme) : undefined }}
                    >
                      {row.hasValue ? row.valueText : "—"}
                      {row.hasValue && row.unit && <em>{row.unit}</em>}
                    </strong>
                  </div>
                  <ValueBarView row={row} theme={theme} thin />
                </div>
              ))}
            </div>
          </section>
        )}
        {detailed.length > 0 && (
          <section class="values-section">
            <header>
              <span>Rows</span>
              <em>{detailed.length}</em>
            </header>
            <div class="data-list values-rows">
              {detailed.map((row) => (
                <div
                  class={`data-row values-row ${row.visible ? "" : "hidden"} ${dragClass(row)}`}
                  key={row.key}
                  title={`${row.bus}${
                    row.path ? ` · ${rowPathWithoutName(row.path, row.name)}` : ""
                  } · right-click for settings`}
                  onContextMenu={(event) => openMenu(event, row)}
                  {...dragProps(row)}
                >
                  <label class="data-check" title="Dim this signal in Values">
                    <input
                      type="checkbox"
                      checked={row.visible}
                      onChange={(event) =>
                        onVisible(row, (event.target as HTMLInputElement).checked)
                      }
                    />
                  </label>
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
                    style={{ color: row.hasValue ? bandColor(row, theme) : undefined }}
                  >
                    {row.valueText}
                    {row.unit && <em>{row.unit}</em>}
                  </div>
                  <div class="data-raw" title={`raw ${row.raw}`}>
                    raw {row.raw}
                  </div>
                  <div class="data-stats">
                    <span>min {row.min}</span>
                    <span>avg {row.avg}</span>
                    <span>max {row.max}</span>
                  </div>
                  <ValueBarView row={row} theme={theme} />
                </div>
              ))}
            </div>
          </section>
        )}
      </div>
      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          label="Values row actions"
          items={[
            {
              label: `${menu.row.layout === "tile" ? "✓ " : "   "}Show as tile`,
              onSelect: () => onLayout(menu.row, "tile"),
            },
            {
              label: `${menu.row.layout === "row" ? "✓ " : "   "}Show as row`,
              onSelect: () => onLayout(menu.row, "row"),
            },
            { label: "bar", separator: true },
            {
              label: `${menu.row.bar === "none" ? "✓ " : "   "}Bar: none`,
              onSelect: () => onBar(menu.row, "none"),
            },
            {
              label: `${menu.row.bar === "range" ? "✓ " : "   "}Bar: range`,
              onSelect: () => onBar(menu.row, "range"),
            },
            {
              label: `${menu.row.bar === "bands" ? "✓ " : "   "}Bar: bands`,
              onSelect: () => onBar(menu.row, "bands"),
              title: "Uses this row's BandSet colours",
            },
            { label: "settings", separator: true },
            {
              label: "Settings…",
              onSelect: () => onConfigure(menu.row),
            },
            {
              label: menu.row.visible ? "Dim row" : "Show row",
              onSelect: () => onVisible(menu.row, !menu.row.visible),
            },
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
