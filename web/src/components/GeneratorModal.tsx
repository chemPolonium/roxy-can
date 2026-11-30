import { useEffect, useRef, useState } from "preact/hooks";
import { ModalHeader } from "./ModalHeader";
import type {
  Bus,
  Catalog,
  CatalogMessage,
  CatalogSignal,
  FlexRaySlotChoice,
  FrTxEntry,
  ReplayBlock,
  TxEntry,
  TxSource,
} from "../types";
import { HostPathPick, fileBrowserOpen } from "./FileBrowser";
import { GroupedSelect } from "./GroupedSelect";
import type { GroupedOption } from "../groupedOptions";
import { formatReplayIds, parseReplayIds } from "../replayIds";

interface Props {
  entries: TxEntry[];
  frTx: FrTxEntry[];
  blocks: ReplayBlock[];
  buses: Bus[];
  frBuses: {
    index: number;
    name: string;
    cluster: string;
    cycleUs: number;
    txSlots: FlexRaySlotChoice[];
  }[];
  catalog: Catalog | null;
  catalogLoading: boolean;
  catalogError: string;
  onToggle: (entry: TxEntry, on: boolean) => void;
  onCycle: (entry: TxEntry, cycleUs: number) => void;
  onFd: (entry: TxEntry, on: boolean) => void;
  onBrs: (entry: TxEntry, on: boolean) => void;
  onHex: (entry: TxEntry, text: string) => void;
  onSource: (entry: TxEntry, src: TxSource) => void;
  onClearSource: (entry: TxEntry, name: string) => void;
  onPinSignal: (entry: TxEntry, name: string, value: number) => void;
  onFrToggle: (entry: FrTxEntry, on: boolean) => void;
  onFrCycle: (entry: FrTxEntry, cycleUs: number) => void;
  onFrHex: (entry: FrTxEntry, text: string) => void;
  onFrAdd: (bus: number, slot: number) => void;
  onFrRemove: (entry: FrTxEntry) => void;
  onAdd: (ch: number, id: number) => void;
  onRemove: (entry: TxEntry) => void;
  onSimulate: (ch: number) => void;
  onBlockAdd: (
    channel: number,
    name: string,
    path: string,
    node: string | null,
  ) => void;
  onBlockToggle: (id: number, on: boolean) => void;
  onBlockEdit: (
    id: number,
    channel: number,
    name: string,
    path: string,
    node: string | null,
    ids: [number, boolean][],
  ) => void;
  /// Clone a block as a new disabled "… copy": the cheap path to
  /// id-filter or node-filter variants of one recording.
  onBlockDuplicate: (id: number) => void;
  onBlockRemove: (id: number) => void;
  onClose: () => void;
}

const KINDS = ["Ramp", "Sine", "Step", "Random", "Triangle", "Counter"];

function NumField({
  value,
  onCommit,
  title,
}: {
  value: number;
  onCommit: (value: number) => void;
  title?: string;
}) {
  const [text, setText] = useState(String(value));
  const [editing, setEditing] = useState(false);
  useEffect(() => {
    if (!editing) setText(String(value));
  }, [value, editing]);
  const commit = () => {
    setEditing(false);
    const parsed = Number(text);
    if (Number.isFinite(parsed)) {
      if (parsed !== value) onCommit(parsed);
    } else {
      setText(String(value));
    }
  };
  return (
    <input
      class="gen-src-num"
      value={text}
      title={title}
      inputMode="decimal"
      onFocus={() => setEditing(true)}
      onInput={(event) => setText((event.target as HTMLInputElement).value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === "Enter") (event.target as HTMLInputElement).blur();
        if (event.key === "Escape") {
          setText(String(value));
          (event.target as HTMLInputElement).blur();
        }
      }}
    />
  );
}

function SeqField({
  seq,
  onCommit,
}: {
  seq: number[];
  onCommit: (seq: number[]) => void;
}) {
  const label = seq.join(", ");
  const [text, setText] = useState(label);
  const [editing, setEditing] = useState(false);
  useEffect(() => {
    if (!editing) setText(label);
  }, [label, editing]);
  const commit = () => {
    setEditing(false);
    const parts = text
      .split(/[\s,;]+/)
      .map((part) => part.trim())
      .filter(Boolean);
    const values: number[] = [];
    for (const part of parts) {
      const parsed = Number(part);
      if (!Number.isFinite(parsed)) {
        setText(label);
        return;
      }
      values.push(parsed);
    }
    if (values.join(",") !== seq.join(",")) onCommit(values);
  };
  return (
    <input
      class="gen-src-seq"
      value={text}
      placeholder="comma-separated values"
      title="Values walked at equal duration; empty toggles Lo/Hi"
      onFocus={() => setEditing(true)}
      onInput={(event) => setText((event.target as HTMLInputElement).value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === "Enter") (event.target as HTMLInputElement).blur();
      }}
    />
  );
}

function SourceRow({
  src,
  onChange,
  onRemove,
}: {
  src: TxSource;
  onChange: (src: TxSource) => void;
  onRemove: () => void;
}) {
  const patch = (next: Partial<TxSource>) => onChange({ ...src, ...next });
  return (
    <div class="gen-src-row">
      <strong class="gen-src-name">{src.name}</strong>
      <select
        value={src.kind}
        title="Waveform shape"
        onChange={(event) =>
          patch({ kind: (event.target as HTMLSelectElement).value })
        }
      >
        {KINDS.map((kind) => (
          <option key={kind} value={kind}>
            {kind}
          </option>
        ))}
      </select>
      <label>
        lo
        <NumField value={src.lo} onCommit={(lo) => patch({ lo })} />
      </label>
      <label>
        hi
        <NumField value={src.hi} onCommit={(hi) => patch({ hi })} />
      </label>
      <label title="One full cycle">
        period
        <NumField
          value={src.periodUs / 1000}
          onCommit={(ms) => patch({ periodUs: Math.max(0, Math.round(ms * 1000)) })}
        />
        ms
      </label>
      <label title="Shift onto the simulation clock">
        phase
        <NumField
          value={src.phaseUs / 1000}
          onCommit={(ms) => patch({ phaseUs: Math.max(0, Math.round(ms * 1000)) })}
        />
        ms
      </label>
      {src.kind === "Random" && (
        <label title="Redraw interval; 0 = every frame">
          redraw
          <NumField
            value={src.redrawUs / 1000}
            onCommit={(ms) =>
              patch({ redrawUs: Math.max(0, Math.round(ms * 1000)) })
            }
          />
          ms
        </label>
      )}
      {src.kind === "Step" && (
        <label class="gen-src-seq-label">
          seq
          <SeqField seq={src.seq} onCommit={(seq) => patch({ seq })} />
        </label>
      )}
      <button
        type="button"
        class="gen-src-remove"
        title="Stop driving this signal"
        onClick={onRemove}
      >
        ×
      </button>
    </div>
  );
}

function SourceEditor({
  entry,
  message,
  signals,
  onSource,
  onClearSource,
  onPinSignal,
}: {
  entry: TxEntry;
  message: CatalogMessage | null;
  signals: CatalogSignal[];
  onSource: (entry: TxEntry, src: TxSource) => void;
  onClearSource: (entry: TxEntry, name: string) => void;
  onPinSignal: (entry: TxEntry, name: string, value: number) => void;
}) {
  const available = signals.filter(
    (signal) => !entry.srcs.some((src) => src.name === signal.name),
  );
  const staticSignals = available;
  const options: GroupedOption[] = available.map((signal) => ({
    key: signal.name,
    group: message?.name || entry.name || hexId(entry.id),
    groupMeta: `${hexId(entry.id)}${message?.extended ? " ext" : ""}`,
    label: signal.name,
    meta: `${signal.unit || "no unit"} · ${signal.min}..${signal.max}`,
    search: [signal.comment, signal.group].filter(Boolean).join(" "),
  }));
  const add = (name: string) => {
    const signal = signals.find((candidate) => candidate.name === name);
    if (!signal) return;
    onSource(entry, {
      name: signal.name,
      kind: "Ramp",
      lo: signal.min,
      hi: signal.max,
      periodUs: 1_000_000,
      phaseUs: 0,
      seq: [],
      seed: 0x5eed1234,
      redrawUs: 0,
    });
  };
  return (
    <div class="gen-srcs">
      {entry.srcs.map((src) => (
        <SourceRow
          key={src.name}
          src={src}
          onChange={(next) => onSource(entry, next)}
          onRemove={() => onClearSource(entry, src.name)}
        />
      ))}
      {staticSignals.length > 0 && (
        <div class="gen-pin-list">
          <span class="gen-pin-title">Static values</span>
          {staticSignals.map((signal) => (
            <label
              key={signal.name}
              class="gen-pin-signal"
              title={`${signal.unit || "no unit"} · ${signal.min}..${signal.max}`}
            >
              <span>{signal.name}</span>
              <NumField
                value={signal.initial ?? signal.min}
                onCommit={(value) => onPinSignal(entry, signal.name, value)}
              />
              <small>{signal.unit}</small>
            </label>
          ))}
        </div>
      )}
      {signals.length === 0 ? (
        <div class="gen-src-empty">
          Load a DBC for this message to drive its signals.
        </div>
      ) : available.length === 0 ? (
        <div class="gen-src-empty">All signals driven.</div>
      ) : (
        <div class="gen-src-add">
          <GroupedSelect
            options={options}
            valueKey=""
            valueLabel=""
            placeholder="Add source…"
            searchPlaceholder="Search signal or unit…"
            ariaLabel={`Add a source to ${message?.name || entry.name || hexId(entry.id)}`}
            className="gen-source-select"
            menuWidth={360}
            noMatchText="No matching signals"
            onPick={(option) => add(option.key)}
          />
        </div>
      )}
    </div>
  );
}

function hexId(id: number): string {
  return `0x${id.toString(16).toUpperCase().padStart(3, "0")}`;
}

function EntryRow({
  entry,
  message,
  signals,
  onToggle,
  onCycle,
  onFd,
  onBrs,
  onHex,
  onSource,
  onClearSource,
  onPinSignal,
  onRemove,
}: {
  entry: TxEntry;
  message: CatalogMessage | null;
  signals: CatalogSignal[];
  onToggle: (entry: TxEntry, on: boolean) => void;
  onCycle: (entry: TxEntry, cycleUs: number) => void;
  onFd: (entry: TxEntry, on: boolean) => void;
  onBrs: (entry: TxEntry, on: boolean) => void;
  onHex: (entry: TxEntry, text: string) => void;
  onSource: (entry: TxEntry, src: TxSource) => void;
  onClearSource: (entry: TxEntry, name: string) => void;
  onPinSignal: (entry: TxEntry, name: string, value: number) => void;
  onRemove: (entry: TxEntry) => void;
}) {
  const [cycle, setCycle] = useState((entry.cycleUs / 1000).toString());
  const cycleRef = useRef(cycle);
  const [hex, setHex] = useState(entry.dataText);
  const hexRef = useRef(hex);
  const [sourcesOpen, setSourcesOpen] = useState(false);

  useEffect(() => {
    const next = (entry.cycleUs / 1000).toString();
    setCycle(next);
    cycleRef.current = next;
  }, [entry.cycleUs]);
  useEffect(() => {
    setHex(entry.dataText);
    hexRef.current = entry.dataText;
  }, [entry.dataText]);

  const commitCycle = () => {
    const ms = Number(cycleRef.current);
    if (!Number.isFinite(ms) || ms < 0) {
      const reset = (entry.cycleUs / 1000).toString();
      setCycle(reset);
      cycleRef.current = reset;
      return;
    }
    onCycle(entry, Math.round(ms * 1000));
  };

  const commitHex = () => {
    const text = hexRef.current.trim();
    if (text && text !== entry.dataText) {
      onHex(entry, text);
    }
  };

  return (
    <div class={`gen-row ${entry.active ? "on" : ""}`}>
      <div class="gen-line">
        <label class="gen-active" title="Transmit this entry">
          <input
            type="checkbox"
            checked={entry.active}
            onChange={(event) =>
              onToggle(entry, (event.target as HTMLInputElement).checked)
            }
          />
          On
        </label>
        <strong class="gen-name">{entry.name || hexId(entry.id)}</strong>
        <span class="gen-id">{hexId(entry.id)}</span>
        {entry.node && <span class="gen-node">{entry.node}</span>}
        {!entry.gateOpen && (
          <span class="gen-warn" title="The owning DBC node is not Simulated">
            node not simulated
          </span>
        )}
        {entry.muted && <span class="gen-warn">muted</span>}
        <button
          type="button"
          class={`mini gen-src-toggle ${entry.srcs.length ? "on" : ""}`}
          title="Edit the waveforms driving this entry's signals"
          onClick={() => setSourcesOpen((open) => !open)}
        >
          Sources{entry.srcs.length ? ` ${entry.srcs.length}` : ""}
        </button>
        <label class="gen-cycle" title="0 = event-triggered">
          Cycle
          <input
            value={cycle}
            onInput={(event) => {
              cycleRef.current = (event.target as HTMLInputElement).value;
              setCycle(cycleRef.current);
            }}
            onBlur={commitCycle}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                (event.target as HTMLInputElement).blur();
              }
            }}
          />
          ms
        </label>
        <label class="gen-fd">
          <input
            type="checkbox"
            checked={entry.fd}
            onChange={(event) =>
              onFd(entry, (event.target as HTMLInputElement).checked)
            }
          />
          FD
        </label>
        <label
          class="gen-fd"
          title="Bit Rate Switch: run the data phase at the bus FD data rate"
        >
          <input
            type="checkbox"
            checked={entry.brs}
            disabled={!entry.fd}
            onChange={(event) =>
              onBrs(entry, (event.target as HTMLInputElement).checked)
            }
          />
          BRS
        </label>
        <span class="spacer" />
        <button
          type="button"
          class="bus-remove"
          onClick={() => onRemove(entry)}
        >
          Remove
        </button>
      </div>
      <div class="gen-line gen-data">
        <input
          class="gen-hex"
          value={hex}
          spellcheck={false}
          placeholder="Hex payload"
          onInput={(event) => {
            hexRef.current = (event.target as HTMLInputElement).value;
            setHex(hexRef.current);
          }}
          onBlur={commitHex}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              (event.target as HTMLInputElement).blur();
            }
          }}
        />
        {entry.sentText && <span class="gen-sent">sent {entry.sentText}</span>}
      </div>
      {sourcesOpen && (
        <SourceEditor
          entry={entry}
          message={message}
          signals={signals}
          onSource={onSource}
          onClearSource={onClearSource}
          onPinSignal={onPinSignal}
        />
      )}
    </div>
  );
}

function BusGroup({
  bus,
  entries,
  catalog,
  catalogLoading,
  catalogError,
  onToggle,
  onCycle,
  onFd,
  onBrs,
  onHex,
  onSource,
  onClearSource,
  onPinSignal,
  onAdd,
  onRemove,
  onSimulate,
}: {
  bus: Bus;
  entries: TxEntry[];
  catalog: Catalog | null;
  catalogLoading: boolean;
  catalogError: string;
  onToggle: (entry: TxEntry, on: boolean) => void;
  onCycle: (entry: TxEntry, cycleUs: number) => void;
  onFd: (entry: TxEntry, on: boolean) => void;
  onBrs: (entry: TxEntry, on: boolean) => void;
  onHex: (entry: TxEntry, text: string) => void;
  onSource: (entry: TxEntry, src: TxSource) => void;
  onClearSource: (entry: TxEntry, name: string) => void;
  onPinSignal: (entry: TxEntry, name: string, value: number) => void;
  onAdd: (ch: number, id: number) => void;
  onRemove: (entry: TxEntry) => void;
  onSimulate: (ch: number) => void;
}) {
  const [addId, setAddId] = useState("");
  const existing = new Set(entries.map((entry) => entry.id));
  const catalogMessages = catalog?.channels[bus.index]?.messages ?? [];
  const messages = catalogMessages.filter((message) => !existing.has(message.id));
  const activeCount = entries.filter((entry) => entry.active).length;
  const nodeCount = bus.can?.nodes.length ?? 0;

  return (
    <section class="gen-bus">
      <div class="gen-bus-head">
        <strong>{bus.name}</strong>
        <span class="gen-meta">
          {entries.length} entries · {activeCount} on
        </span>
        <button
          type="button"
          class="mini"
          disabled={entries.length === 0}
          title="Turn on every entry on this bus"
          onClick={() => entries.forEach((entry) => onToggle(entry, true))}
        >
          All on
        </button>
        <button
          type="button"
          class="mini"
          disabled={entries.length === 0}
          title="Turn off every entry on this bus"
          onClick={() => entries.forEach((entry) => onToggle(entry, false))}
        >
          All off
        </button>
        <button
          type="button"
          class="mini"
          disabled={nodeCount === 0}
          title={
            nodeCount === 0
              ? bus.descriptions.length === 0
                ? "Load a DBC or CAN ARXML on this bus first"
                : "No transmitter nodes declared on this bus"
              : "Set every node on this bus to Simulated; entries still need On to transmit"
          }
          onClick={() => onSimulate(bus.index)}
        >
          Simulate nodes
        </button>
        <span class="spacer" />
        <select
          value={addId}
          disabled={catalogLoading || messages.length === 0}
          onChange={(event) =>
            setAddId((event.target as HTMLSelectElement).value)
          }
        >
          <option value="">
            {catalogLoading
              ? "Loading messages…"
              : catalogError
                ? "Catalog unavailable"
                : catalogMessages.length === 0
                  ? "No DBC messages"
                  : messages.length === 0
                    ? "All messages added"
                    : "Add message…"}
          </option>
          {messages.map((message) => (
            <option key={message.id} value={message.id}>
              {hexId(message.id)} {message.name}
            </option>
          ))}
        </select>
        <button
          type="button"
          disabled={!addId}
          title="Add a message entry to this bus"
          onClick={() => {
            if (addId) {
              onAdd(bus.index, Number(addId));
              setAddId("");
            }
          }}
        >
          Add entry
        </button>
      </div>
      {entries.length === 0 ? (
        <div class="gen-empty">
          No generator entries on this bus. Add a DBC message above.
        </div>
      ) : (
        entries.map((entry) => {
          const message =
            catalogMessages.find((candidate) => candidate.id === entry.id) ??
            null;
          return (
            <EntryRow
              key={`${entry.channel}:${entry.id}`}
              entry={entry}
              message={message}
              signals={message?.signals ?? []}
              onToggle={onToggle}
              onCycle={onCycle}
              onFd={onFd}
              onBrs={onBrs}
              onHex={onHex}
              onSource={onSource}
              onClearSource={onClearSource}
              onPinSignal={onPinSignal}
              onRemove={onRemove}
            />
          );
        })
      )}
    </section>
  );
}

function FrEntryRow({
  entry,
  cycleUs,
  onToggle,
  onCycle,
  onHex,
  onRemove,
}: {
  entry: FrTxEntry;
  cycleUs: number;
  onToggle: (entry: FrTxEntry, on: boolean) => void;
  onCycle: (entry: FrTxEntry, cycleUs: number) => void;
  onHex: (entry: FrTxEntry, text: string) => void;
  onRemove: (entry: FrTxEntry) => void;
}) {
  const cycleText = (source: FrTxEntry) =>
    cycleUs > 0
      ? Math.max(1, Math.round(source.cycleUs / cycleUs)).toString()
      : (source.cycleUs / 1000).toString();
  const [cycle, setCycle] = useState(cycleText(entry));
  const cycleRef = useRef(cycle);
  const [hex, setHex] = useState(entry.dataText);
  const hexRef = useRef(hex);
  useEffect(() => {
    const next = cycleText(entry);
    setCycle(next);
    cycleRef.current = next;
  }, [entry.cycleUs, cycleUs]);
  useEffect(() => {
    setHex(entry.dataText);
    hexRef.current = entry.dataText;
  }, [entry.dataText]);
  return (
    <div class={`gen-row ${entry.active ? "on" : ""}`}>
      <div class="gen-line">
        <label class="gen-active">
          <input
            type="checkbox"
            checked={entry.active}
            onChange={(event) =>
              onToggle(entry, (event.target as HTMLInputElement).checked)
            }
          />
          On
        </label>
        <strong class="gen-name">
          {entry.name || `slot ${entry.slot}`}
        </strong>
        <span class="gen-id">slot {entry.slot}</span>
        {entry.node && <span class="gen-node">{entry.node}</span>}
        {entry.muted && <span class="gen-warn">muted</span>}
        {entry.undescribed && <span class="gen-warn">undescribed</span>}
        <label
          class="gen-cycle"
          title={
            cycleUs > 0
              ? `Enter whole communication cycles; one cycle is ${(cycleUs / 1000).toFixed(3)} ms`
              : "No cluster cycle time is available; enter milliseconds"
          }
        >
          {cycleUs > 0 ? "Every" : "Cycle"}
          <input
            value={cycle}
            onInput={(event) => {
              cycleRef.current = (event.target as HTMLInputElement).value;
              setCycle(cycleRef.current);
            }}
            onBlur={() => {
              const count = Number(cycleRef.current);
              if (!Number.isFinite(count) || count <= 0) {
                setCycle(cycleText(entry));
                cycleRef.current = cycleText(entry);
                return;
              }
              onCycle(
                entry,
                Math.round(count * (cycleUs > 0 ? cycleUs : 1000)),
              );
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                (event.target as HTMLInputElement).blur();
              }
            }}
          />
          {cycleUs > 0 ? "cycles" : "ms"}
        </label>
        <span class="spacer" />
        <button
          type="button"
          class="bus-remove"
          onClick={() => onRemove(entry)}
        >
          Remove
        </button>
      </div>
      <div class="gen-line gen-data">
        <input
          class="gen-hex"
          value={hex}
          spellcheck={false}
          placeholder="Hex payload"
          onInput={(event) => {
            hexRef.current = (event.target as HTMLInputElement).value;
            setHex(hexRef.current);
          }}
          onBlur={() => {
            const text = hexRef.current.trim();
            if (text && text !== entry.dataText) onHex(entry, text);
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              (event.target as HTMLInputElement).blur();
            }
          }}
        />
        {entry.sentText && <span class="gen-sent">sent {entry.sentText}</span>}
      </div>
    </div>
  );
}

function FrBusGroup({
  bus,
  entries,
  onToggle,
  onCycle,
  onHex,
  onAdd,
  onRemove,
}: {
  bus: {
    index: number;
    name: string;
    cluster: string;
    cycleUs: number;
    txSlots: FlexRaySlotChoice[];
  };
  entries: FrTxEntry[];
  onToggle: (entry: FrTxEntry, on: boolean) => void;
  onCycle: (entry: FrTxEntry, cycleUs: number) => void;
  onHex: (entry: FrTxEntry, text: string) => void;
  onAdd: (bus: number, slot: number) => void;
  onRemove: (entry: FrTxEntry) => void;
}) {
  const [slot, setSlot] = useState("");
  const existingSlots = new Set(entries.map((entry) => entry.slot));
  const available = bus.txSlots.filter(
    (choice) => !existingSlots.has(choice.slot),
  );
  const parsed = Number(slot);
  return (
    <section class="gen-bus">
      <div class="gen-bus-head">
        <strong>{bus.name}</strong>
        <span class="gen-meta">
          {bus.cluster || "unnamed cluster"} · {entries.length} entries
        </span>
        <button
          type="button"
          class="mini"
          disabled={entries.length === 0}
          title="Turn on every FlexRay entry on this bus"
          onClick={() => entries.forEach((entry) => onToggle(entry, true))}
        >
          All on
        </button>
        <button
          type="button"
          class="mini"
          disabled={entries.length === 0}
          title="Turn off every FlexRay entry on this bus"
          onClick={() => entries.forEach((entry) => onToggle(entry, false))}
        >
          All off
        </button>
        <span class="spacer" />
        {bus.txSlots.length > 0 ? (
          <select
            class="gen-slot"
            value={slot}
            title="Only slots declared as transmitted by a cluster node are listed"
            onChange={(event) =>
              setSlot((event.target as HTMLSelectElement).value)
            }
          >
            <option value="">Select a transmitted slot…</option>
            {available.map((choice) => (
              <option key={choice.slot} value={choice.slot}>
                {choice.slot} · {choice.name} ({choice.node})
              </option>
            ))}
          </select>
        ) : (
          <input
            class="gen-slot"
            value={slot}
            placeholder={
              bus.cluster
                ? "No transmitted slots declared"
                : "No cluster description"
            }
            disabled
            title={
              bus.cluster
                ? "The cluster description declares no slot with a sending node"
                : "Load a FIBEX or ARXML cluster description first"
            }
          />
        )}
        <button
          type="button"
          disabled={!Number.isInteger(parsed) || parsed <= 0}
          title={
            bus.txSlots.length === 0
              ? "Load a cluster description that declares transmitted slots first"
              : "Add the selected slot"
          }
          onClick={() => {
            onAdd(bus.index, parsed);
            setSlot("");
          }}
        >
          Add slot
        </button>
      </div>
      {entries.length === 0 ? (
        <div class="gen-empty">
          No FlexRay entries on this bus. Add a slot the description
          schedules.
        </div>
      ) : (
        entries.map((entry) => (
          <FrEntryRow
            key={`${entry.bus}:${entry.slot}`}
            entry={entry}
            cycleUs={bus.cycleUs}
            onToggle={onToggle}
            onCycle={onCycle}
            onHex={onHex}
            onRemove={onRemove}
          />
        ))
      )}
    </section>
  );
}

export function GeneratorModal({
  entries,
  frTx,
  blocks,
  buses,
  frBuses,
  catalog,
  catalogLoading,
  catalogError,
  onToggle,
  onCycle,
  onFd,
  onBrs,
  onHex,
  onSource,
  onClearSource,
  onPinSignal,
  onFrToggle,
  onFrCycle,
  onFrHex,
  onFrAdd,
  onFrRemove,
  onAdd,
  onRemove,
  onSimulate,
  onBlockAdd,
  onBlockToggle,
  onBlockEdit,
  onBlockDuplicate,
  onBlockRemove,
  onClose,
}: Props) {
  const [blockName, setBlockName] = useState("");
  const [blockNode, setBlockNode] = useState("");
  const [blockBus, setBlockBus] = useState(buses[0]?.index ?? 0);
  const [editId, setEditId] = useState<number | null>(null);
  const [editName, setEditName] = useState("");
  const [editNode, setEditNode] = useState("");
  const [editBus, setEditBus] = useState(0);
  const [editPath, setEditPath] = useState("");
  const [editIds, setEditIds] = useState("");
  const [editError, setEditError] = useState("");

  const beginBlockEdit = (block: ReplayBlock) => {
    setEditId(block.id);
    setEditName(block.name);
    setEditNode(block.nodeFilter ?? "");
    setEditBus(block.channel);
    setEditPath(block.path);
    setEditIds(formatReplayIds(block.ids));
    setEditError("");
  };
  const saveBlockEdit = (block: ReplayBlock) => {
    if (!editPath.trim()) {
      setEditError("choose a log file");
      return;
    }
    const parsed = parseReplayIds(editIds);
    if (parsed.error) {
      setEditError(parsed.error);
      return;
    }
    onBlockEdit(
      block.id,
      editBus,
      editName.trim() || block.name,
      editPath.trim(),
      editNode.trim() || null,
      parsed.ids,
    );
    setEditId(null);
  };
  useEffect(() => {
    if (!buses.some((bus) => bus.index === blockBus)) {
      setBlockBus(buses[0]?.index ?? 0);
    }
  }, [buses, blockBus]);
  useEffect(() => {
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !fileBrowserOpen()) onClose();
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [onClose]);

  const active = entries.filter((entry) => entry.active).length;

  return (
    <div class="modal-backdrop" onMouseDown={onClose}>
      <div
        class="generator-modal"
        role="dialog"
        aria-modal="true"
        aria-label="Interactive generator"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <ModalHeader title="Interactive Generator" onClose={onClose}>
          <span>{entries.length} entries · {active} on</span>
        </ModalHeader>
        <div class="gen-body">
          {buses.map((bus) => (
            <BusGroup
              key={bus.index}
              bus={bus}
              entries={entries.filter((entry) => entry.channel === bus.index)}
              catalog={catalog}
              catalogLoading={catalogLoading}
              catalogError={catalogError}
              onToggle={onToggle}
              onCycle={onCycle}
              onFd={onFd}
              onBrs={onBrs}
              onHex={onHex}
              onSource={onSource}
              onClearSource={onClearSource}
              onPinSignal={onPinSignal}
              onAdd={onAdd}
              onRemove={onRemove}
              onSimulate={onSimulate}
            />
          ))}
          {frBuses.map((bus) => (
            <FrBusGroup
              key={`fr${bus.index}`}
              bus={bus}
              entries={frTx.filter((entry) => entry.bus === bus.index)}
              onToggle={onFrToggle}
              onCycle={onFrCycle}
              onHex={onFrHex}
              onAdd={onFrAdd}
              onRemove={onFrRemove}
            />
          ))}

          <section class="gen-block">
            <h3>Replay blocks</h3>
            {blocks.length === 0 ? (
              <p class="hint">
                Replay a recorded ASC/BLF into a simulated bus, optionally
                filtering to the frames one DBC node sends.
              </p>
            ) : (
              blocks.map((block) => (
                <div class="gen-block-item" key={block.id}>
                  <div class={`gen-block-row ${block.enabled ? "on" : ""}`}>
                    <label>
                      <input
                        type="checkbox"
                        checked={block.enabled}
                        onChange={(event) =>
                          onBlockToggle(
                            block.id,
                            (event.target as HTMLInputElement).checked,
                          )
                        }
                      />
                      On
                    </label>
                    <strong>{block.name}</strong>
                    <span>
                      {buses.find((bus) => bus.index === block.channel)?.name ??
                        `CAN${block.channel + 1}`}
                      {" · "}
                      {block.nodeFilter ?? "all nodes"}
                      {block.ids.length > 0 &&
                        ` · ${block.ids.length} id${block.ids.length === 1 ? "" : "s"}`}
                    </span>
                    <em>
                      {block.enabled ? `${block.frames} frames` : "off"}
                    </em>
                    <span class="gen-block-path" title={block.path}>
                      {block.path.split(/[\\/]/).pop()}
                    </span>
                    {block.error && (
                      <span class="gen-block-error" title={block.error}>
                        load failed
                      </span>
                    )}
                    <button
                      type="button"
                      class="mini"
                      title="Duplicate this block (same log and filters; starts off)"
                      onClick={() => onBlockDuplicate(block.id)}
                    >
                      Copy
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        editId === block.id
                          ? setEditId(null)
                          : beginBlockEdit(block)
                      }
                    >
                      {editId === block.id ? "Close" : "Edit"}
                    </button>
                    <button
                      type="button"
                      class="bus-remove"
                      onClick={() => onBlockRemove(block.id)}
                    >
                      Remove
                    </button>
                  </div>
                  {editId === block.id && (
                    <div class="gen-block-edit">
                      <input
                        value={editName}
                        placeholder="Block name"
                        onInput={(event) =>
                          setEditName(
                            (event.target as HTMLInputElement).value,
                          )
                        }
                      />
                      <select
                        value={editBus}
                        onChange={(event) =>
                          setEditBus(
                            Number((event.target as HTMLSelectElement).value),
                          )
                        }
                      >
                        {buses.map((bus) => (
                          <option key={bus.index} value={bus.index}>
                            {bus.name}
                          </option>
                        ))}
                      </select>
                      <input
                        value={editNode}
                        placeholder="DBC node (optional)"
                        onInput={(event) =>
                          setEditNode(
                            (event.target as HTMLInputElement).value,
                          )
                        }
                      />
                      <input
                        value={editIds}
                        placeholder="IDs (hex: 100, 3F4x; empty = all)"
                        title="Filter the block to these CAN ids; a trailing x forces an extended id"
                        onInput={(event) =>
                          setEditIds(
                            (event.target as HTMLInputElement).value,
                          )
                        }
                      />
                      <span class="gen-block-path" title={editPath}>
                        {editPath.split(/[\\/]/).pop() || "no log"}
                      </span>
                      <HostPathPick
                        label="Replace log…"
                        accept=".asc,.blf"
                        onPick={(path) => setEditPath(path)}
                      />
                      <button type="button" onClick={() => setEditId(null)}>
                        Cancel
                      </button>
                      <button type="button" onClick={() => saveBlockEdit(block)}>
                        Save
                      </button>
                      {editError && (
                        <span class="gen-block-error">{editError}</span>
                      )}
                    </div>
                  )}
                </div>
              ))
            )}
            <div class="gen-block-add">
              <input
                value={blockName}
                placeholder="Block name"
                onInput={(event) =>
                  setBlockName((event.target as HTMLInputElement).value)
                }
              />
              <select
                value={blockBus}
                onChange={(event) =>
                  setBlockBus(Number((event.target as HTMLSelectElement).value))
                }
              >
                {buses.map((bus) => (
                  <option key={bus.index} value={bus.index}>
                    {bus.name}
                  </option>
                ))}
              </select>
              <input
                value={blockNode}
                placeholder="DBC node (optional)"
                onInput={(event) =>
                  setBlockNode((event.target as HTMLInputElement).value)
                }
              />
              <HostPathPick
                label="Add from log…"
                accept=".asc,.blf"
                onPick={(path) => {
                  onBlockAdd(
                    blockBus,
                    blockName.trim(),
                    path,
                    blockNode.trim() || null,
                  );
                  setBlockName("");
                  setBlockNode("");
                }}
              />
            </div>
          </section>
        </div>
        <p class="hint picker-hint">
          Entries transmit only when On and their DBC node is Simulated. On a
          Real bus they also need an attached adapter. Cycle 0 is
          event-triggered.
        </p>
      </div>
    </div>
  );
}
