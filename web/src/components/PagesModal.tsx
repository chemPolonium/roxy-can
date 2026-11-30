import { useEffect, useMemo, useState } from "preact/hooks";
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
import type { PanelInstanceInfo } from "./DockSlot";
import type { Recorder } from "../types";

interface Props {
  dock: DockState;
  instances: PanelInstanceInfo[];
  recorders: Recorder[];
  onPick: (ref: string) => void;
  onNew: (kind: "values" | "state") => void;
  onRename: (kind: "values" | "state", id: number, name: string) => void;
  onDelete: (kind: "values" | "state", id: number) => void;
  onNewRecorder: () => void;
  onToggleRecorder: (id: number) => void;
  onRemoveRecorder: (id: number) => void;
  onRenameRecorder: (id: number, name: string) => void;
  onSetRecorderPath: (id: number, path: string) => void;
  onSetRecorderFilter: (id: number, text: string) => void;
  onClose: () => void;
}

interface Row {
  key: string;
  kind: string;
  id: number;
  name: string;
  count?: number;
  managed: boolean;
  recorder?: Recorder;
}

function slotOf(dock: DockState, row: Row, instances: PanelInstanceInfo[]) {
  const first = instances.find((entry) => entry.kind === row.kind)?.id;
  const slots = dock.panels[dock.layout];
  const at = slots.findIndex((value) => {
    const ref = parsePanelRef(value);
    if (!ref || ref.kind !== row.kind) return false;
    if (row.managed) return ref.window === 0 ? row.id === first : ref.window === row.id;
    return ref.window === 0;
  });
  return at >= 0 ? layoutInfo(dock.layout).slotLabels[at] ?? "" : "";
}

export function PagesModal({
  dock,
  instances,
  recorders,
  onPick,
  onNew,
  onRename,
  onDelete,
  onNewRecorder,
  onToggleRecorder,
  onRemoveRecorder,
  onRenameRecorder,
  onSetRecorderPath,
  onSetRecorderFilter,
  onClose,
}: Props) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string>(() => {
    const first = instances[0];
    return first ? panelRef(first.kind, first.id) : "messages";
  });
  const [nameDraft, setNameDraft] = useState("");
  const [pathDraft, setPathDraft] = useState("");
  const [filterDraft, setFilterDraft] = useState("");

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const rows = useMemo(() => {
    const needle = query.trim().toLowerCase();
    const out: { group: string; rows: Row[] }[] = [];
    for (const group of ["Live", "Stream", "Analysis"] as const) {
      const groupRows: Row[] = [];
      for (const panel of PANELS.filter((entry) => entry.group === group)) {
        if (panel.id === "values" || panel.id === "state") {
          const managed = instances.filter((entry) => entry.kind === panel.id);
          for (const entry of managed) {
            groupRows.push({
              key: panelRef(panel.id, entry.id),
              kind: panel.id,
              id: entry.id,
              name: entry.name,
              count: entry.count,
              managed: true,
            });
          }
          continue;
        }
        groupRows.push({
          key: panel.id,
          kind: panel.id,
          id: 0,
          name: panel.label,
          managed: false,
        });
      }
      const filtered = needle
        ? groupRows.filter(
            (row) =>
              row.name.toLowerCase().includes(needle) ||
              panelLabel(panelRefKind(row.key))
                .toLowerCase()
                .includes(needle),
          )
        : groupRows;
      if (filtered.length > 0) out.push({ group, rows: filtered });
    }
    if (recorders.length > 0) {
      const needle = query.trim().toLowerCase();
      const rows = recorders
        .filter(
          (recorder) =>
            !needle ||
            recorder.name.toLowerCase().includes(needle) ||
            recorder.recordPath.toLowerCase().includes(needle),
        )
        .map((recorder) => ({
          key: `record#${recorder.id}`,
          kind: "record",
          id: recorder.id,
          name: recorder.name,
          managed: false,
          recorder,
        }));
      if (rows.length > 0) out.push({ group: "Recorders", rows });
    }
    return out;
  }, [instances, query, recorders]);

  const selectedRef = parsePanelRef(selected);
  const selectedRow =
    rows.flatMap((group) => group.rows).find((row) => row.key === selected) ??
    null;
  const selectedInstance =
    selectedRef?.kind === "values" || selectedRef?.kind === "state"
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
  const managed =
    selectedRef?.kind === "values" || selectedRef?.kind === "state";
  const sameKind = instances.filter((entry) => entry.kind === selectedRef?.kind);

  useEffect(() => {
    setNameDraft(selectedInstance?.name ?? selectedRecorder?.name ?? "");
    setPathDraft(selectedRecorder?.recordPath ?? "");
    setFilterDraft(selectedRecorder?.filterText ?? "");
  }, [
    selected,
    selectedInstance?.name,
    selectedRecorder?.name,
    selectedRecorder?.recordPath,
    selectedRecorder?.filterText,
  ]);

  const commitName = () => {
    const name = nameDraft.trim();
    if (selectedRecorder && name && name !== selectedRecorder.name) {
      onRenameRecorder(selectedRecorder.id, name);
      return;
    }
    if (managed && selectedInstance && name && name !== selectedInstance.name) {
      onRename(selectedInstance.kind, selectedInstance.id, name);
    }
  };

  const commitPath = () => {
    if (selectedRecorder && pathDraft.trim() !== selectedRecorder.recordPath) {
      onSetRecorderPath(selectedRecorder.id, pathDraft.trim());
    }
  };

  const commitFilter = () => {
    if (selectedRecorder && filterDraft.trim() !== selectedRecorder.filterText) {
      onSetRecorderFilter(selectedRecorder.id, filterDraft.trim());
    }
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
            Slots show {layoutInfo(dock.layout).label}; hidden pages stay here.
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
                {group.rows.map((row) => {
                  const slot = row.recorder
                    ? row.recorder.recording
                      ? "Recording"
                      : "Idle"
                    : slotOf(dock, row, instances);
                  const active = row.key === selected;
                  return (
                    <button
                      type="button"
                      key={row.key}
                      class={`pages-row ${active ? "on" : ""}`}
                      aria-pressed={active}
                      onClick={() => setSelected(row.key)}
                      onDblClick={() => {
                        if (!row.recorder) onPick(row.key);
                      }}
                    >
                      <span class="pages-type">
                        {row.recorder
                          ? "R"
                          : row.managed
                            ? row.kind === "values"
                              ? "V"
                              : "S"
                            : panelLabel(panelRefKind(row.key)).slice(0, 1)}
                      </span>
                      <span class="pages-name">{row.name}</span>
                      {typeof row.count === "number" && (
                        <em>{row.count}</em>
                      )}
                      <span
                        class={`pages-slot ${slot && slot !== "Hidden" ? "" : "hidden"}`}
                      >
                        {slot || "Hidden"}
                      </span>
                    </button>
                  );
                })}
                {(group.group === "Live" && group.rows.length === 0) && (
                  <div class="pages-empty">No instances.</div>
                )}
              </section>
            ))}
          </div>
          <div class="pages-detail">
            {selectedRow && selectedRecorder && (
              <>
                <div class="pages-detail-title">
                  <span class="pages-type pages-type-large">R</span>
                  <div>
                    <strong>{selectedRecorder.name}</strong>
                    <small>
                      Recorder module
                      {selectedRecorder.id === 1 ? " · primary" : ""}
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
                  <span>File</span>
                  <input
                    value={pathDraft}
                    placeholder="Record/name.asc"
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
                </label>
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
                    {selectedRecorder.recording ? "Recording" : "Idle"}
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
                    onClick={() => onToggleRecorder(selectedRecorder.id)}
                  >
                    {selectedRecorder.recording ? "Stop" : "Start"}
                  </button>
                  {selectedRecorder.id > 1 && (
                    <button
                      type="button"
                      class="danger"
                      onClick={() => onRemoveRecorder(selectedRecorder.id)}
                    >
                      Delete
                    </button>
                  )}
                </div>
                <p class="pages-note">
                  Each recorder has its own filter and file and can run in
                  parallel. The toolbar Record button drives the primary
                  recorder; extra modules are controlled here.
                </p>
              </>
            )}
            {selectedRow && !selectedRecorder && (
              <>
                <div class="pages-detail-title">
                  <span class="pages-type pages-type-large">
                    {managed
                      ? selectedRef?.kind === "values"
                        ? "V"
                        : "S"
                      : panelLabel(panelRefKind(selectedRow.key)).slice(0, 1)}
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
                  <button
                    type="button"
                    class="primary"
                    onClick={() => onPick(selectedRow.key)}
                  >
                    Show in focused slot
                  </button>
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
          <span class="spacer" />
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}
