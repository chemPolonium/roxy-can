import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import type { JSX } from "preact";
import {
  PANELS,
  layoutInfo,
  panelLabel,
  panelRef,
  panelRefKind,
  parsePanelRef,
  type DockState,
} from "../dockLayout";
import { ModalHeader } from "./ModalHeader";
import { ContextMenu } from "./ContextMenu";
import { PanelIcon, type PanelInstanceInfo } from "./DockSlot";
import type { MeasurementFilter, Recorder } from "../types";

interface Props {
  dock: DockState;
  instances: PanelInstanceInfo[];
  recorders: Recorder[];
  measurementFilters: MeasurementFilter[];
  recorderFilters: Record<string, string>;
  windowFilters: Record<string, string>;
  windowEnabled: Record<string, boolean>;
  onPick: (ref: string) => void;
  onPickSlot: (ref: string, slot: number) => void;
  onNew: (kind: "values" | "state" | "trace" | "messages" | "signals") => void;
  onRename: (kind: InstanceKind, id: number, name: string) => void;
  onDelete: (kind: InstanceKind, id: number) => void;
  onNewRecorder: () => void;
  onToggleRecorder: (id: number) => void;
  onRemoveRecorder: (id: number) => void;
  onRenameRecorder: (id: number, name: string) => void;
  onSetRecorderPath: (id: number, path: string) => void;
  onSetRecorderFilter: (id: number, text: string) => void;
  onSetRecorderEnabled: (id: number, enabled: boolean) => void;
  onAddFilter: () => void;
  onUpdateFilter: (id: string, patch: Partial<MeasurementFilter>) => void;
  onDeleteFilter: (id: string) => void;
  onAssignFilter: (recorder: number, filterId: string | null) => void;
  onAssignWindowFilter: (
    kind: FilterableKind,
    id: number,
    filterId: string | null,
  ) => void;
  onSetWindowEnabled: (
    kind: FilterableKind,
    id: number,
    enabled: boolean,
  ) => void;
  focus?: PagesFocus | null;
  onClose: () => void;
}

type FilterableKind = "values" | "state" | "signals" | "trace" | "messages";

export type PagesFocus =
  | { kind: "recorders" }
  | { kind: "window"; instanceKind: FilterableKind; instanceId: number };
type InstanceKind = "values" | "state" | "trace" | "messages" | "signals";

function isFilterableKind(kind: string): kind is FilterableKind {
  return ["values", "state", "signals", "trace", "messages"].includes(kind);
}

interface ModuleTarget {
  kind: "record" | "window";
  id: number;
  filterKind?: FilterableKind;
}

interface Row {
  key: string;
  kind: string;
  id: number;
  name: string;
  count?: number;
  managed: boolean;
  recorder?: Recorder;
  filter?: MeasurementFilter;
  module?: ModuleTarget;
  /// Modules fed by this Filter, shown as an indented subtree.
  children?: Row[];
}

function slotIndexOf(
  dock: DockState,
  row: Row,
  instances: PanelInstanceInfo[],
) {
  const first = instances.find((entry) => entry.kind === row.kind)?.id;
  const slots = dock.panels[dock.layout];
  return slots.findIndex((value) => {
    const ref = parsePanelRef(value);
    if (!ref || ref.kind !== row.kind) return false;
    if (row.managed) {
      return ref.window === 0 ? row.id === first : ref.window === row.id;
    }
    return ref.window === 0;
  });
}

function slotOf(dock: DockState, row: Row, instances: PanelInstanceInfo[]) {
  const at = slotIndexOf(dock, row, instances);
  return at >= 0 ? layoutInfo(dock.layout).slotLabels[at] ?? "" : "";
}

export function PagesModal({
  dock,
  instances,
  recorders,
  measurementFilters,
  recorderFilters,
  windowFilters,
  windowEnabled,
  onPick,
  onPickSlot,
  onNew,
  onRename,
  onDelete,
  onNewRecorder,
  onToggleRecorder,
  onRemoveRecorder,
  onRenameRecorder,
  onSetRecorderPath,
  onSetRecorderFilter,
  onSetRecorderEnabled,
  onAddFilter,
  onUpdateFilter,
  onDeleteFilter,
  onAssignFilter,
  onAssignWindowFilter,
  onSetWindowEnabled,
  focus = null,
  onClose,
}: Props) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string>(() => {
    if (focus?.kind === "recorders") {
      const first = recorders[0];
      if (first) return `record#${first.id}`;
    } else if (focus?.kind === "window") {
      return panelRef(focus.instanceKind, focus.instanceId);
    }
    const first = instances[0];
    return first ? panelRef(first.kind, first.id) : "messages";
  });
  const [nameDraft, setNameDraft] = useState("");
  const [pathDraft, setPathDraft] = useState("");
  const [filterDraft, setFilterDraft] = useState("");
  const [filterTextDraft, setFilterTextDraft] = useState("");
  const pathInputRef = useRef<HTMLInputElement>(null);
  const [expanded, setExpanded] = useState<Set<string>>(() => {
    const initial = new Set<string>();
    if (measurementFilters.length > 0) {
      initial.add(`filter#${measurementFilters[0].id}`);
    }
    if (focus?.kind === "recorders") {
      const first = recorders[0];
      const filterId = first ? recorderFilters[String(first.id)] : undefined;
      if (filterId) initial.add(`filter#${filterId}`);
    } else if (focus?.kind === "window") {
      const filterId =
        windowFilters[`${focus.instanceKind}:${focus.instanceId}`];
      if (filterId) initial.add(`filter#${filterId}`);
    }
    return initial;
  });
  useEffect(() => {
    if (!focus) return;
    let inner = 0;
    const outer = window.requestAnimationFrame(() => {
      // The dialog and expanded filter rows mount after the state change;
      // wait two frames before bringing the focused row into view.
      inner = window.requestAnimationFrame(() => {
        document
          .querySelector(".pages-modal .pages-row.on")
          ?.scrollIntoView({ block: "nearest" });
      });
    });
    return () => {
      window.cancelAnimationFrame(outer);
      window.cancelAnimationFrame(inner);
    };
  }, [focus]);
  const toggleExpanded = (key: string) =>
    setExpanded((old) => {
      const next = new Set(old);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  const [dropTarget, setDropTarget] = useState<string | null>(null);
  const [rowMenu, setRowMenu] = useState<{
    row: Row;
    x: number;
    y: number;
  } | null>(null);

  const assignedFilterFor = (module: ModuleTarget) =>
    module.kind === "record"
      ? recorderFilters[String(module.id)] ?? ""
      : module.filterKind
        ? windowFilters[`${module.filterKind}:${module.id}`] ?? ""
        : "";

  const openRowMenu = (event: MouseEvent, row: Row) => {
    if (!row.module) return;
    event.preventDefault();
    event.stopPropagation();
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    setSelected(row.key);
    setRowMenu({
      row,
      x: event.clientX > 0 ? event.clientX : rect.left + 16,
      y: event.clientY > 0 ? event.clientY : rect.bottom,
    });
  };

  const openRowMenuAt = (row: Row, target: HTMLElement) => {
    if (!row.module) return;
    setSelected(row.key);
    const rect = target.getBoundingClientRect();
    setRowMenu({ row, x: rect.left + 16, y: rect.bottom });
  };

  const readModule = (event: DragEvent): ModuleTarget | null => {
    const raw =
      event.dataTransfer?.getData("application/x-roxy-filter-module") ??
      event.dataTransfer?.getData("text/plain") ??
      "";
    try {
      const parsed = JSON.parse(raw) as Partial<ModuleTarget>;
      if (parsed.kind === "record" && Number.isInteger(parsed.id)) {
        return { kind: "record", id: Number(parsed.id) };
      }
      if (
        parsed.kind === "window" &&
        Number.isInteger(parsed.id) &&
        typeof parsed.filterKind === "string" &&
        isFilterableKind(parsed.filterKind)
      ) {
        return {
          kind: "window",
          id: Number(parsed.id),
          filterKind: parsed.filterKind,
        };
      }
    } catch {
      // Not one of our drags.
    }
    return null;
  };

  const assignModule = (module: ModuleTarget, filterId: string | null) => {
    if (module.kind === "record") {
      onAssignFilter(module.id, filterId);
    } else if (module.filterKind) {
      onAssignWindowFilter(module.filterKind, module.id, filterId);
    }
  };

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const rows = useMemo(() => {
    const needle = query.trim().toLowerCase();
    const matches = (name: string, extra = "") =>
      !needle ||
      name.toLowerCase().includes(needle) ||
      extra.toLowerCase().includes(needle);
    const out: { group: string; rows: Row[] }[] = [];

    // Measurement Setup reads as a data path: a Filter owns the Recorders and
    // observer pages assigned to it. Modules without a Filter stay visible at
    // the end of the same group.
    const setupRows: Row[] = [];
    for (const filter of measurementFilters) {
      if (!matches(filter.name, filter.text)) continue;
      const children: Row[] = [];
      for (const recorder of recorders) {
        if (recorderFilters[String(recorder.id)] !== filter.id) continue;
        children.push({
          key: `record#${recorder.id}`,
          kind: "record",
          id: recorder.id,
          name: recorder.name,
          managed: false,
          recorder,
          module: { kind: "record", id: recorder.id },
        });
      }
      for (const [key, filterId] of Object.entries(windowFilters)) {
        if (filterId !== filter.id) continue;
        const [kind, rawId] = key.split(":");
        if (!isFilterableKind(kind)) continue;
        const id = Number(rawId);
        const instance = instances.find(
          (entry) => entry.kind === kind && entry.id === id,
        );
        children.push({
          key: panelRef(kind, instance?.id ?? id),
          kind,
          id,
          name: instance?.name ?? panelLabel(panelRefKind(kind)),
          count: instance?.count,
          managed: !!instance,
          module: { kind: "window", id, filterKind: kind },
        });
      }
      setupRows.push({
        key: `filter#${filter.id}`,
        kind: "filter",
        id: 0,
        name: filter.name,
        managed: false,
        filter,
        children,
      });
    }
    for (const recorder of recorders) {
      if (recorderFilters[String(recorder.id)]) continue;
      if (!matches(recorder.name, recorder.recordPath)) continue;
      setupRows.push({
        key: `record#${recorder.id}`,
        kind: "record",
        id: recorder.id,
        name: recorder.name,
        managed: false,
        recorder,
        module: { kind: "record", id: recorder.id },
      });
    }
    if (setupRows.length > 0) {
      out.push({ group: "Measurement Setup", rows: setupRows });
    }

    const streamRows: Row[] = [];
    const analysisRows: Row[] = [];
    for (const panel of PANELS) {
      if (
        panel.id === "values" ||
        panel.id === "state" ||
        panel.id === "trace" ||
        panel.id === "messages" ||
        panel.id === "signals"
      ) {
        for (const entry of instances.filter(
          (candidate) => candidate.kind === panel.id,
        )) {
          streamRows.push({
            key: panelRef(panel.id, entry.id),
            kind: panel.id,
            id: entry.id,
            name: entry.name,
            count: entry.count,
            managed: true,
            module: { kind: "window", id: entry.id, filterKind: panel.id },
          });
        }
        continue;
      }
      analysisRows.push({
        key: panel.id,
        kind: panel.id,
        id: 0,
        name: panel.label,
        managed: false,
      });
    }
    const filterRows = (rows: Row[]) =>
      needle
        ? rows.filter(
            (row) =>
              row.name.toLowerCase().includes(needle) ||
              panelLabel(panelRefKind(row.key)).toLowerCase().includes(needle),
          )
        : rows;
    const filteredStream = filterRows(streamRows);
    const filteredAnalysis = filterRows(analysisRows);
    if (filteredStream.length > 0) {
      out.push({ group: "Stream", rows: filteredStream });
    }
    if (filteredAnalysis.length > 0) {
      out.push({ group: "Analysis", rows: filteredAnalysis });
    }
    return out;
  }, [
    dock,
    instances,
    query,
    recorders,
    measurementFilters,
    recorderFilters,
    windowFilters,
  ]);

  const allRows = rows.flatMap((group) =>
    group.rows.flatMap((row) => [row, ...(row.children ?? [])]),
  );
  const selectedRef = parsePanelRef(selected);
  const selectedRow = allRows.find((row) => row.key === selected) ?? null;
  const selectedInstance = selectedRef
    ? instances.find((entry) => {
        if (entry.kind !== selectedRef.kind) return false;
        if (selectedRef.window) return entry.id === selectedRef.window;
        const first = instances.find(
          (candidate) => candidate.kind === selectedRef.kind,
        );
        return entry.id === first?.id;
      })
    : undefined;
  const selectedRecorder = selectedRow?.recorder;
  const selectedFilter = selectedRow?.filter;
  const assignedWindows = selectedFilter
    ? Object.entries(windowFilters)
        .filter(([, filter]) => filter === selectedFilter.id)
        .map(([key]) => key)
    : [];
  const assignedCount = selectedFilter
    ? Object.values(recorderFilters).filter(
        (filter) => filter === selectedFilter.id,
      ).length + assignedWindows.length
    : 0;
  const filterIds = new Set(measurementFilters.map((filter) => filter.id));
  const unassignedModules =
    recorders.filter((recorder) => {
      const id = recorderFilters[String(recorder.id)];
      return !id || !filterIds.has(id);
    }).length +
    instances.filter((instance) => {
      if (!isFilterableKind(instance.kind)) return false;
      const id = windowFilters[`${instance.kind}:${instance.id}`];
      return !id || !filterIds.has(id);
    }).length;
  const managed = !!selectedInstance;
  const filterKind =
    selectedRow && isFilterableKind(selectedRow.kind)
      ? selectedRow.kind
      : null;
  const filterable =
    !!filterKind && !selectedRecorder && !selectedFilter;
  const filterKey = selectedRow ? `${selectedRow.kind}:${selectedRow.id}` : "";
  const sameKind = instances.filter((entry) => entry.kind === selectedRef?.kind);
  const selectedSlotIndex = selectedRow
    ? slotIndexOf(dock, selectedRow, instances)
    : -1;
  const slotLabels = layoutInfo(dock.layout).slotLabels;

  useEffect(() => {
    setNameDraft(
      selectedInstance?.name ??
        selectedRecorder?.name ??
        selectedFilter?.name ??
        "",
    );
    setPathDraft(selectedRecorder?.recordPath ?? "");
    setFilterDraft(selectedRecorder?.filterText ?? "");
    setFilterTextDraft(selectedFilter?.text ?? "");
  }, [
    selected,
    selectedInstance?.name,
    selectedRecorder?.name,
    selectedRecorder?.recordPath,
    selectedRecorder?.filterText,
    selectedFilter?.name,
    selectedFilter?.text,
  ]);

  const commitName = () => {
    const name = nameDraft.trim();
    if (selectedFilter && name && name !== selectedFilter.name) {
      onUpdateFilter(selectedFilter.id, { name });
      return;
    }
    if (selectedRecorder && name && name !== selectedRecorder.name) {
      onRenameRecorder(selectedRecorder.id, name);
      return;
    }
    if (managed && selectedInstance && name && name !== selectedInstance.name) {
      onRename(selectedInstance.kind, selectedInstance.id, name);
    }
  };

  const commitFilterText = () => {
    if (selectedFilter && filterTextDraft !== selectedFilter.text) {
      onUpdateFilter(selectedFilter.id, { text: filterTextDraft });
    }
  };

  const commitPath = () => {
    if (selectedRecorder && pathDraft.trim() !== selectedRecorder.recordPath) {
      onSetRecorderPath(selectedRecorder.id, pathDraft.trim());
    }
  };

  const insertPathCode = (token: string) => {
    const input = pathInputRef.current;
    if (!input) {
      setPathDraft((old) => `${old}${token}`);
      return;
    }
    // Choosing from the code menu moves focus out of the input, so its old
    // caret is not where the user is looking; append at the end instead.
    const focused = document.activeElement === input;
    const start = focused
      ? (input.selectionStart ?? input.value.length)
      : input.value.length;
    const end = focused ? (input.selectionEnd ?? start) : start;
    const next = `${input.value.slice(0, start)}${token}${input.value.slice(end)}`;
    setPathDraft(next);
    if (selectedRecorder) {
      onSetRecorderPath(selectedRecorder.id, next.trim());
    }
    requestAnimationFrame(() => {
      input.focus();
      const at = start + token.length;
      input.setSelectionRange(at, at);
    });
  };

  const commitFilter = () => {
    if (selectedRecorder && filterDraft.trim() !== selectedRecorder.filterText) {
      onSetRecorderFilter(selectedRecorder.id, filterDraft.trim());
    }
  };

  const renderRow = (row: Row, depth: number): JSX.Element[] => {
    const slot = row.filter
      ? row.filter.enabled
        ? `${Object.values(recorderFilters).filter((filter) => filter === row.filter?.id).length +
            Object.values(windowFilters).filter((filter) => filter === row.filter?.id).length} mod`
        : "Off"
      : row.recorder
        ? row.recorder.recording
          ? "Recording"
          : "Idle"
        : slotOf(dock, row, instances);
    const active = row.key === selected;
    const hasChildren = (row.children?.length ?? 0) > 0;
    const open = hasChildren && expanded.has(row.key);
    const toggle = (event: Event) => {
      event.stopPropagation();
      toggleExpanded(row.key);
    };
    return [
      <button
        type="button"
        key={row.key}
        class={`pages-row ${active ? "on" : ""} ${
          row.filter && dropTarget === row.key ? "drop-target" : ""
        }`}
        style={{ paddingLeft: `${6 + depth * 16}px` }}
        aria-pressed={active}
        title={
          row.module
            ? "Click to select · right-click or Shift+F10 to assign a filter · double-click to open"
            : "Click to select"
        }
        draggable={!!row.module}
        onDragStart={(event) => {
          if (!row.module) return;
          event.dataTransfer?.setData(
            "application/x-roxy-filter-module",
            JSON.stringify(row.module),
          );
          if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
        }}
        onDragOver={(event) => {
          if (!row.filter) return;
          event.preventDefault();
          if (dropTarget !== row.key) setDropTarget(row.key);
        }}
        onDragLeave={(event) => {
          if (!row.filter) return;
          const next = event.relatedTarget as Node | null;
          if (
            dropTarget === row.key &&
            (!next || !(event.currentTarget as HTMLElement).contains(next))
          ) {
            setDropTarget(null);
          }
        }}
        onDrop={(event) => {
          if (!row.filter) return;
          event.preventDefault();
          const module = readModule(event);
          if (module) assignModule(module, row.filter.id);
          setDropTarget(null);
        }}
        onClick={() => setSelected(row.key)}
        onContextMenu={(event) => openRowMenu(event, row)}
        onKeyDown={(event) => {
          if (
            event.key === "ContextMenu" ||
            (event.shiftKey && event.key === "F10")
          ) {
            if (!row.module) return;
            event.preventDefault();
            event.stopPropagation();
            openRowMenuAt(row, event.currentTarget as HTMLElement);
          }
        }}
        onDblClick={() => {
          if (!row.recorder && !row.filter) onPick(row.key);
        }}
      >
        {hasChildren && (
          <span
            class="pages-chevron"
            role="button"
            tabIndex={0}
            aria-label={`Toggle modules under ${row.name}`}
            onClick={toggle}
            onKeyDown={(event) => {
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                toggle(event);
              }
            }}
          >
            {open ? "▾" : "▸"}
          </span>
        )}
        <span class="pages-type">
          <PanelIcon
            panel={row.filter ? "filter" : row.recorder ? "record" : row.key}
          />
        </span>
        <span class="pages-name">{row.name}</span>
        {typeof row.count === "number" && <em>{row.count}</em>}
        <span class={`pages-slot ${slot && slot !== "Hidden" ? "" : "hidden"}`}>
          {slot || "Hidden"}
        </span>
      </button>,
      ...(open
        ? (row.children ?? []).flatMap((child) => renderRow(child, depth + 1))
        : []),
    ];
  };

  return (
    <div class="modal-backdrop" onMouseDown={onClose}>
      <div
        class="pages-modal"
        role="dialog"
        aria-modal="true"
        aria-label="Pages"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <ModalHeader title="Pages" onClose={onClose} />
        <div class="pages-toolbar">
          <input
            type="search"
            class="pages-search"
            placeholder="Filter pages…"
            value={query}
            onInput={(event) =>
              setQuery((event.target as HTMLInputElement).value)
            }
          />
          <span class="pages-hint">
            Filters expand to their modules. Drag a module to a filter, or
            right-click it to assign one. Slots show {layoutInfo(dock.layout).label};
            hidden pages stay here.
          </span>
        </div>
        <div class="pages-body">
          <div class="pages-tree">
            {rows.length === 0 && (
              <div class="pages-empty">No pages match this filter.</div>
            )}
            {rows.map((group) => (
              <section key={group.group} class="pages-group">
                <div class="pages-group-head">{group.group}</div>
                {group.rows.map((row) => renderRow(row, 0))}
                {group.group === "Measurement Setup" && (
                  <div
                    class={`pages-dropzone ${
                      dropTarget === "__unassigned" ? "on" : ""
                    }`}
                    onDragOver={(event) => {
                      event.preventDefault();
                      if (dropTarget !== "__unassigned") {
                        setDropTarget("__unassigned");
                      }
                    }}
                    onDragLeave={(event) => {
                      const next = event.relatedTarget as Node | null;
                      if (
                        (!next ||
                          !(event.currentTarget as HTMLElement).contains(next)) &&
                        dropTarget === "__unassigned"
                      ) {
                        setDropTarget(null);
                      }
                    }}
                    onDrop={(event) => {
                      event.preventDefault();
                      const module = readModule(event);
                      if (module) assignModule(module, null);
                      setDropTarget(null);
                    }}
                  >
                    <span>Unassigned</span>
                    <em>{unassignedModules} modules</em>
                    <small>Drag a module here to remove its Filter</small>
                  </div>
                )}
              </section>
            ))}
          </div>
          <div class="pages-detail">
            {selectedRow && selectedFilter && (
              <>
                <div class="pages-detail-title">
                  <span class="pages-type pages-type-large">
                    <PanelIcon panel="filter" />
                  </span>
                  <div>
                    <strong>{selectedFilter.name}</strong>
                    <small>
                      Filter module · {assignedCount} recorder
                      {assignedCount === 1 ? "" : "s"}
                    </small>
                  </div>
                </div>
                <label class="pages-field">
                  <span>Name</span>
                  <input
                    value={nameDraft}
                    maxLength={80}
                    onInput={(event) =>
                      setNameDraft((event.target as HTMLInputElement).value)
                    }
                    onBlur={commitName}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        (event.target as HTMLInputElement).blur();
                      }
                    }}
                  />
                </label>
                <label class="pages-field">
                  <span>Only ids / FR slots</span>
                  <input
                    value={filterTextDraft}
                    placeholder="100, CAN1:3F4x, FR0:13"
                    spellcheck={false}
                    onInput={(event) =>
                      setFilterTextDraft(
                        (event.target as HTMLInputElement).value,
                      )
                    }
                    onBlur={commitFilterText}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        (event.target as HTMLInputElement).blur();
                      }
                    }}
                  />
                </label>
                <div class="pages-actions">
                  <button
                    type="button"
                    class={selectedFilter.enabled ? "primary" : ""}
                    onClick={() =>
                      onUpdateFilter(selectedFilter.id, {
                        enabled: !selectedFilter.enabled,
                      })
                    }
                  >
                    {selectedFilter.enabled ? "Connected" : "Disconnected"}
                  </button>
                  <button
                    type="button"
                    class="danger"
                    onClick={() => onDeleteFilter(selectedFilter.id)}
                  >
                    Delete
                  </button>
                </div>
                <p class="pages-note">
                  Disconnecting a filter stops every recorder assigned to it.
                  The filter text is pushed to all assigned recorders when it
                  changes.
                </p>
                {assignedCount > 0 && (
                  <p class="pages-note">
                    <b>Modules:</b>{" "}
                    {[
                      ...recorders
                        .filter(
                          (recorder) =>
                            recorderFilters[String(recorder.id)] ===
                            selectedFilter.id,
                        )
                        .map((recorder) => recorder.name),
                      ...assignedWindows.map((key) => {
                        const [kind, id] = key.split(":");
                        const instance = instances.find(
                          (entry) =>
                            entry.kind === kind && entry.id === Number(id),
                        );
                        return instance?.name ?? panelLabel(panelRefKind(kind));
                      }),
                    ].join(", ")}
                  </p>
                )}
              </>
            )}
            {selectedRow && selectedRecorder && (
              <>
                <div class="pages-detail-title">
                  <span class="pages-type pages-type-large">
                    <PanelIcon panel="record" />
                  </span>
                  <div>
                    <strong>{selectedRecorder.name}</strong>
                    <small>Recorder module</small>
                  </div>
                </div>
                <label class="pages-field">
                  <span>Name</span>
                  <input
                    value={nameDraft}
                    maxLength={80}
                    onInput={(event) =>
                      setNameDraft((event.target as HTMLInputElement).value)
                    }
                    onBlur={commitName}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        (event.target as HTMLInputElement).blur();
                      }
                    }}
                  />
                </label>
                <label class="pages-field">
                  <span>Input filter</span>
                  <select
                    value={recorderFilters[String(selectedRecorder.id)] ?? ""}
                    onChange={(event) =>
                      onAssignFilter(
                        selectedRecorder.id,
                        (event.target as HTMLSelectElement).value || null,
                      )
                    }
                  >
                    <option value="">No filter (record everything)</option>
                    {measurementFilters.map((filter) => (
                      <option key={filter.id} value={filter.id}>
                        {filter.name}
                      </option>
                    ))}
                  </select>
                </label>
                <label class="pages-field">
                  <span>File</span>
                  <div class="pages-file-row">
                    <input
                      ref={pathInputRef}
                      value={pathDraft}
                      placeholder="Record/run_{date}_{time}.asc"
                      spellcheck={false}
                      onInput={(event) =>
                        setPathDraft((event.target as HTMLInputElement).value)
                      }
                      onBlur={commitPath}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          (event.target as HTMLInputElement).blur();
                        }
                      }}
                    />
                    <select
                      class="field-codes"
                      value=""
                      title="Insert a field code into the file name"
                      onChange={(event) => {
                        const token = event.currentTarget.value;
                        if (token) insertPathCode(token);
                      }}
                    >
                      <option value="">Field codes…</option>
                      <option value="{date}">Date</option>
                      <option value="{time}">Time</option>
                      <option value="{index}">Index</option>
                    </select>
                  </div>
                </label>
                <p class="pages-note">
                  Field codes expand when each file opens: {"{date}"} is the
                  day, {"{time}"} the clock and {"{index}"} a per-session
                  counter. Without a code the recorder appends its timestamp.
                </p>
                <label class="pages-field">
                  <span>Only ids / FR slots</span>
                  <input
                    value={filterDraft}
                    placeholder="100, CAN1:3F4x, FR0:13"
                    spellcheck={false}
                    onInput={(event) =>
                      setFilterDraft((event.target as HTMLInputElement).value)
                    }
                    onBlur={commitFilter}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        (event.target as HTMLInputElement).blur();
                      }
                    }}
                  />
                </label>
                <div class="pages-meta">
                  <span>
                    <b>State</b>{" "}
                    {!selectedRecorder.enabled
                      ? "Disconnected"
                      : selectedRecorder.recording
                        ? "Recording"
                        : "Idle"}
                  </span>
                  <span>
                    <b>Last</b>{" "}
                    {selectedRecorder.lastRecord || "nothing written yet"}
                  </span>
                </div>
                <div class="pages-actions">
                  <button
                    type="button"
                    class="primary"
                    disabled={!selectedRecorder.enabled}
                    title={
                      selectedRecorder.enabled
                        ? selectedRecorder.recording
                          ? "Stop this recorder"
                          : "Start this recorder"
                        : "Reconnect this recorder before starting"
                    }
                    onClick={() => onToggleRecorder(selectedRecorder.id)}
                  >
                    {selectedRecorder.recording ? "Stop" : "Start"}
                  </button>
                  <button
                    type="button"
                    class={selectedRecorder.enabled ? "" : "danger"}
                    onClick={() =>
                      onSetRecorderEnabled(
                        selectedRecorder.id,
                        !selectedRecorder.enabled,
                      )
                    }
                  >
                    {selectedRecorder.enabled ? "Disconnect" : "Connect"}
                  </button>
                  <button
                    type="button"
                    class="danger"
                    disabled={recorders.length <= 1}
                    title={
                      recorders.length <= 1
                        ? "Keep at least one recorder"
                        : `Delete ${selectedRecorder.name}`
                    }
                    onClick={() => onRemoveRecorder(selectedRecorder.id)}
                  >
                    Delete
                  </button>
                </div>
                <p class="pages-note">
                  Each recorder has its own filter and file and runs
                  independently; Start/Stop and Connect/Disconnect apply only
                  to this module.
                </p>
              </>
            )}
            {selectedRow && !selectedRecorder && !selectedFilter && (
              <>
                <div class="pages-detail-title">
                  <span class="pages-type pages-type-large">
                    <PanelIcon panel={selectedRow.key} />
                  </span>
                  <div>
                    <strong>
                      {selectedInstance?.name ?? selectedRow.name}
                    </strong>
                    <small>
                      {panelLabel(panelRefKind(selectedRow.key))}
                      {selectedRef?.window
                        ? ` · instance ${selectedRef.window}`
                        : " · single instance"}
                    </small>
                  </div>
                </div>
                {managed && selectedInstance && (
                  <label class="pages-field">
                    <span>Name</span>
                    <input
                      value={nameDraft}
                      maxLength={80}
                      onInput={(event) =>
                        setNameDraft((event.target as HTMLInputElement).value)
                      }
                      onBlur={commitName}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          (event.target as HTMLInputElement).blur();
                        }
                      }}
                    />
                  </label>
                )}
                {filterable && filterKind && (
                  <label class="pages-field">
                    <span>Input filter</span>
                    <select
                      value={windowFilters[filterKey] ?? ""}
                      onChange={(event) =>
                        onAssignWindowFilter(
                          filterKind,
                          selectedRow.id,
                          (event.target as HTMLSelectElement).value || null,
                        )
                      }
                    >
                      <option value="">No filter (show everything)</option>
                      {measurementFilters.map((filter) => (
                        <option key={filter.id} value={filter.id}>
                          {filter.name}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                <div class="pages-meta">
                  <span>
                    <b>Slot</b>{" "}
                    {slotOf(dock, selectedRow, instances) || "Hidden"}
                  </span>
                  {typeof selectedInstance?.count === "number" && (
                    <span>
                      <b>Signals</b> {selectedInstance.count}
                    </span>
                  )}
                </div>
                <div class="pages-actions">
                  <label class="pages-slot-pick">
                    <span>Slot</span>
                    <select
                      value={
                        selectedSlotIndex >= 0
                          ? String(selectedSlotIndex)
                          : ""
                      }
                      onChange={(event) => {
                        const slot = Number(
                          (event.target as HTMLSelectElement).value,
                        );
                        if (Number.isInteger(slot)) {
                          onPickSlot(selectedRow.key, slot);
                        }
                      }}
                    >
                      <option value="" disabled>
                        Assign to…
                      </option>
                      {slotLabels.map((label, index) => (
                        <option key={label} value={index}>
                          {label}
                        </option>
                      ))}
                    </select>
                  </label>
                  {filterable && filterKind && (
                    <button
                      type="button"
                      class={windowEnabled[filterKey] === false ? "danger" : ""}
                      onClick={() =>
                        onSetWindowEnabled(
                          filterKind,
                          selectedRow.id,
                          windowEnabled[filterKey] === false,
                        )
                      }
                    >
                      {windowEnabled[filterKey] === false
                        ? "Connect"
                        : "Disconnect"}
                    </button>
                  )}
                  {managed && selectedInstance && (
                    <button
                      type="button"
                      class="danger"
                      disabled={sameKind.length <= 1}
                      title={
                        sameKind.length <= 1
                          ? "Keep at least one instance of this type"
                          : `Delete ${selectedInstance.name}`
                      }
                      onClick={() =>
                        onDelete(selectedInstance.kind, selectedInstance.id)
                      }
                    >
                      Delete
                    </button>
                  )}
                </div>
                {managed && sameKind.length <= 1 && (
                  <p class="pages-note">
                    Keep at least one {panelLabel(panelRefKind(selectedRow.key))};
                    create another instance before deleting this one.
                  </p>
                )}
                <p class="pages-note">
                  Slot assignment is saved with the workspace. Hiding a page
                  means assigning another page to its slot; hidden instances
                  remain here and keep their signals.
                </p>
              </>
            )}
          </div>
        </div>
        <div class="pages-footer">
          <button type="button" class="mini" onClick={() => onNew("values")}>
            + New Values
          </button>
          <button type="button" class="mini" onClick={() => onNew("state")}>
            + New State
          </button>
          <button type="button" class="mini" onClick={onNewRecorder}>
            + New Recorder
          </button>
          <button type="button" class="mini" onClick={() => onNew("signals")}>
            + New Graphic
          </button>
          <button type="button" class="mini" onClick={() => onNew("trace")}>
            + New Trace
          </button>
          <button type="button" class="mini" onClick={() => onNew("messages")}>
            + New Messages
          </button>
          <button type="button" class="mini" onClick={onAddFilter}>
            + New Filter
          </button>
          <span class="spacer" />
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
        {rowMenu?.row.module && (
          <ContextMenu
            x={rowMenu.x}
            y={rowMenu.y}
            label="Assign filter"
            heading={`Assign ${rowMenu.row.name} to filter`}
            zIndex={120}
            onClose={() => setRowMenu(null)}
          >
            {(() => {
              const module = rowMenu.row.module;
              const assigned = assignedFilterFor(module);
              const choose = (filterId: string | null) => {
                assignModule(module, filterId);
                setRowMenu(null);
              };
              return (
                <>
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => choose(null)}
                  >
                    {assigned ? "   No filter (unassigned)" : "✓ No filter (unassigned)"}
                  </button>
                  {measurementFilters.map((filter) => (
                    <button
                      key={filter.id}
                      type="button"
                      role="menuitem"
                      title={
                        filter.text.trim()
                          ? `Filter text: ${filter.text.trim()}`
                          : "No id restriction"
                      }
                      onClick={() => choose(filter.id)}
                    >
                      {assigned === filter.id ? "✓ " : "   "}
                      {filter.name}
                      {filter.enabled ? "" : " (disconnected)"}
                    </button>
                  ))}
                  {measurementFilters.length === 0 && (
                    <button type="button" role="menuitem" disabled>
                      Add a filter with + New Filter first
                    </button>
                  )}
                </>
              );
            })()}
          </ContextMenu>
        )}
      </div>
    </div>
  );
}
