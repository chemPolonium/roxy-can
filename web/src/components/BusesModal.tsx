import { useEffect, useRef, useState } from "preact/hooks";
import type {
  ArxmlScan,
  Bus,
  BusDescription,
  Hardware,
  HwChannel,
} from "../types";
import { HostPathPick, fileBrowserOpen } from "./FileBrowser";
import { ConfirmDialog } from "./ConfirmDialog";
import { ContextMenu } from "./ContextMenu";
import { ModalHeader } from "./ModalHeader";

/// An uploaded description dropped onto Buses (or queued before Buses opened)
/// waiting for the user to confirm the target bus.
export interface DroppedDescription {
  name: string;
  path: string;
  kind: "dbc" | "arxml" | "fibex";
}

interface Props {
  buses: Bus[];
  projectFolder: string | null;
  realBus: boolean;
  wireLocked: boolean;
  hardware: Hardware | null;
  loading: boolean;
  error: string;
  onRefresh: () => void;
  onAddBus: (kind: "can" | "flexray" | "ethernet") => void;
  onRemoveBus: (bus: number) => void;
  onRenameBus: (bus: number, name: string) => void;
  onSetRates: (bus: number, arb: number, fd: number) => void;
  onAddDescription: (
    bus: number,
    kind: string,
    path: string,
    cluster?: string,
  ) => void;
  onRemoveDescription: (
    bus: number,
    kind: string,
    path: string,
    cluster?: string,
  ) => void;
  arxmlScan: ArxmlScan | null;
  onScanArxml: (path: string) => void;
  onSetNodeRole: (bus: number, node: string, simulated: boolean) => void;
  onRemoveFr: (bus: number) => void;
  onRemoveEth: (bus: number) => void;
  onAttach: (bus: number, driver: string, index: number) => void;
  onDetach: (bus: number) => void;
  onAttachFr: (bus: number, index: number) => void;
  onDetachFr: (bus: number) => void;
  onAttachEth: (bus: number, device: string) => void;
  onDetachEth: (bus: number) => void;
  onSetReal: (real: boolean) => void;
  pendingDescription: DroppedDescription | null;
  onClearPendingDescription: () => void;
  onDropDescription: (file: File) => Promise<void>;
  onClose: () => void;
}

const ARB_RATES = [10, 50, 100, 125, 250, 500, 800, 1000];
const FD_RATES = [0, 1000, 2000, 4000, 5000, 8000];

function channelKey(channel: HwChannel): string {
  return `${channel.driver}:${channel.index}`;
}

function channelLabel(channel: HwChannel): string {
  const tag = channel.driver === "Vector" ? "V" : "K";
  return `[${tag}] ${channel.name}${channel.detail ? ` · ${channel.detail}` : ""}`;
}

function fileName(path: string): string {
  const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  const base = cut >= 0 ? path.slice(cut + 1) : path;
  // Uploads land in the per-user folder as <nanosecond-stamp>_<name>; the
  // stamp is storage detail, not part of the file the user picked.
  return base.replace(/^\d{10,}_/, "");
}

function slotLabel(bus: Bus): string {
  return bus.kind === "flexray"
    ? `FR${bus.index}`
    : bus.kind === "ethernet"
      ? `ETH${bus.index}`
      : `CAN${bus.index + 1}`;
}

function busKindLabel(kind: string): string {
  return kind === "can"
    ? "CAN"
    : kind === "flexray"
      ? "FlexRay"
      : "Ethernet";
}

function busKey(bus: Bus): string {
  return `${bus.kind}:${bus.index}`;
}

function rateOptions(standard: number[], current: number): number[] {
  const values = standard.includes(current)
    ? [...standard]
    : [...standard, current];
  return values.sort((a, b) => a - b);
}

function DescriptionList({
  bus,
  kind,
  descriptions,
  scan,
  onScan,
  onAdd,
  onRemove,
  onError,
  accept,
  allowCluster,
  initialPath,
}: {
  bus: number;
  kind: string;
  descriptions: BusDescription[];
  scan: ArxmlScan | null;
  onScan: (path: string) => void;
  onAdd: (bus: number, kind: string, path: string, cluster?: string) => void;
  onRemove: (bus: number, kind: string, path: string, cluster?: string) => void;
  onError: (message: string) => void;
  accept: string;
  allowCluster: boolean;
  initialPath: string | null;
}) {
  const [pending, setPending] = useState<string | null>(null);
  const matches =
    pending && scan?.path === pending
      ? scan.clusters.filter((cluster) => cluster.kind === kind)
      : [];

  useEffect(() => {
    if (!pending || !scan || scan.path !== pending) return;
    const usable = scan.clusters.filter((cluster) => cluster.kind === kind);
    if (usable.length === 1 && allowCluster) {
      onAdd(bus, kind, pending, usable[0].name);
      setPending(null);
    } else if (usable.length === 0) {
      onError(
        `That ARXML declares no ${kind === "can" ? "CAN" : kind === "flexray" ? "FlexRay" : "Ethernet"} cluster`,
      );
      setPending(null);
    }
  }, [pending, scan, kind, bus, allowCluster, onAdd, onError]);

  const pick = (path: string) => {
    if (path.toLowerCase().endsWith(".arxml") && allowCluster) {
      setPending(path);
      onScan(path);
      return;
    }
    onAdd(bus, kind, path);
  };

  return (
    <div class="bus-descriptions">
      <span class="bus-descriptions-label">Descriptions</span>
      <div class="bus-description-list">
        {descriptions.length === 0 && (
          <span class="hint">None bound; frames stay raw.</span>
        )}
        {descriptions.map((desc) => (
          <span
            class="description-chip"
            key={`${desc.kind}:${desc.path}:${desc.cluster ?? ""}`}
            title={desc.cluster ? `${desc.path} · ${desc.cluster}` : desc.path}
          >
            <em>{desc.kind.toUpperCase()}</em>
            {fileName(desc.path)}
            {desc.cluster && <span class="description-cluster">{desc.cluster}</span>}
            <button
              type="button"
              class="description-remove"
              aria-label={`Remove ${fileName(desc.path)}`}
              onClick={() =>
                onRemove(bus, kind, desc.path, desc.cluster || undefined)
              }
            >
              ×
            </button>
          </span>
        ))}
      </div>
      {pending && (
        <div class="arxml-chooser" role="group" aria-label="Choose a cluster">
          <span title={pending}>
            {fileName(pending)}: choose the cluster for this bus
          </span>
          {matches.map((cluster) => (
            <button
              type="button"
              key={cluster.name}
              onClick={() => {
                onAdd(bus, kind, pending, cluster.name);
                setPending(null);
              }}
            >
              {cluster.name}
            </button>
          ))}
          <button type="button" class="mini" onClick={() => setPending(null)}>
            Cancel
          </button>
        </div>
      )}
      <HostPathPick
        label="Add description…"
        accept={accept}
        initialPath={initialPath}
        onError={onError}
        onPick={pick}
      />
    </div>
  );
}

function BusCard({
  bus,
  channels,
  projectFolder,
  realBus,
  loading,
  onAttach,
  onDetach,
  onRemove,
  onRename,
  onSetRates,
  scan,
  onScan,
  onAddDescription,
  onRemoveDescription,
  onSetNodeRole,
  onError,
}: {
  bus: Bus;
  channels: HwChannel[];
  projectFolder: string | null;
  realBus: boolean;
  loading: boolean;
  onAttach: (bus: number, driver: string, index: number) => void;
  onDetach: (bus: number) => void;
  onRemove: (bus: number) => void;
  onRename: (bus: number, name: string) => void;
  onSetRates: (bus: number, arb: number, fd: number) => void;
  scan: ArxmlScan | null;
  onScan: (path: string) => void;
  onAddDescription: (
    bus: number,
    kind: string,
    path: string,
    cluster?: string,
  ) => void;
  onRemoveDescription: (
    bus: number,
    kind: string,
    path: string,
    cluster?: string,
  ) => void;
  onSetNodeRole: (bus: number, node: string, simulated: boolean) => void;
  onError: (message: string) => void;
}) {
  const can = bus.can;
  const nodes = can?.nodes ?? [];
  const attached = can?.attached ?? null;
  const [name, setName] = useState(bus.name);
  const nameRef = useRef(bus.name);
  const [arb, setArb] = useState(can?.bitrateKbps ?? 0);
  const [fd, setFd] = useState(can?.fdDataKbps ?? 0);
  const ratesRef = useRef({ arb: can?.bitrateKbps ?? 0, fd: can?.fdDataKbps ?? 0 });
  const [channelChoice, setChannelChoice] = useState("");
  const selected =
    channels.find((channel) => channelKey(channel) === channelChoice) ?? null;

  useEffect(() => {
    setName(bus.name);
    nameRef.current = bus.name;
  }, [bus.name]);
  useEffect(() => {
    setArb(can?.bitrateKbps ?? 0);
    setFd(can?.fdDataKbps ?? 0);
    ratesRef.current = { arb: can?.bitrateKbps ?? 0, fd: can?.fdDataKbps ?? 0 };
  }, [can?.bitrateKbps ?? 0, can?.fdDataKbps ?? 0]);

  const commitName = () => {
    const value = nameRef.current.trim();
    if (!value) {
      setName(bus.name);
      nameRef.current = bus.name;
      return;
    }
    if (value !== bus.name) {
      onRename(bus.index, value);
    }
  };

  const changeRates = (next: { arb: number; fd: number }) => {
    ratesRef.current = next;
    setArb(next.arb);
    setFd(next.fd);
    onSetRates(bus.index, next.arb, next.fd);
  };
  const simulated = nodes.filter((node) => node.simulated).length;
  const role = attached
    ? realBus
      ? `Real · ${attached.driver} ch${attached.adapter}`
      : "Attached · parked"
    : nodes.length > 0
      ? `${simulated}/${nodes.length} simulated`
      : "No hardware";

  return (
    <section class="bus-card" id={`bus-card-${bus.index}`}>
      <div class="bus-head">
        <input
          class="bus-name-input"
          id={`bus-name-${bus.index}`}
          value={name}
          aria-label="Bus name"
          onInput={(event) => {
            nameRef.current = (event.target as HTMLInputElement).value;
            setName(nameRef.current);
          }}
          onBlur={commitName}
          onKeyDown={(event) => {
            if (event.key === "Enter") (event.target as HTMLInputElement).blur();
            if (event.key === "Escape") {
              setName(bus.name);
              nameRef.current = bus.name;
              (event.target as HTMLInputElement).blur();
            }
          }}
        />
        <span
          class={`bus-role ${
            attached ? (realBus ? "real" : "attached") : "sim"
          }`}
          title={
            attached
              ? realBus
                ? "Attached adapter is used on the wire"
                : "Adapter configured; Bus mode is Local only"
              : nodes.length > 0
                ? "These nodes generate traffic in this session"
                : "No adapter attached and no DBC nodes"
          }
        >
          {role}
        </span>
        <label class="rate-field">
          Arb
          <select
            value={arb}
            onChange={(event) => {
              const value = Number((event.target as HTMLSelectElement).value);
              changeRates({ ...ratesRef.current, arb: value });
            }}
          >
            {rateOptions(ARB_RATES, arb).map((value) => (
              <option key={value} value={value}>
                {value} kbit/s
              </option>
            ))}
          </select>
        </label>
        <label class="rate-field">
          FD data
          <select
            value={fd}
            onChange={(event) => {
              const value = Number((event.target as HTMLSelectElement).value);
              changeRates({ ...ratesRef.current, fd: value });
            }}
          >
            {rateOptions(FD_RATES, fd).map((value) => (
              <option key={value} value={value}>
                {value === 0 ? "classic" : `${value} kbit/s`}
              </option>
            ))}
          </select>
        </label>
        <span class="bus-dbcs">
          {bus.descriptions.length > 0
            ? `${bus.descriptions.length} description${
                bus.descriptions.length === 1 ? "" : "s"
              }`
            : "no description"}
        </span>
        <button
          type="button"
          class="bus-remove"
          onClick={() => onRemove(bus.index)}
        >
          Remove
        </button>
      </div>

      <DescriptionList
        bus={bus.index}
        kind="can"
        descriptions={bus.descriptions}
        scan={scan}
        onScan={onScan}
        onAdd={onAddDescription}
        onRemove={onRemoveDescription}
        onError={onError}
        accept=".dbc,.arxml"
        allowCluster
        initialPath={projectFolder}
      />

      {nodes.length > 0 && (
        <div class="bus-nodes">
          <span class="bus-nodes-label">Nodes</span>
          <div class="bus-node-list">
            {nodes.map((node) => (
              <label
                class={`node-chip ${node.simulated ? "on" : ""}`}
                key={node.name}
                title={`${node.entries} generator ${
                  node.entries === 1 ? "entry" : "entries"
                }; click to ${
                  node.simulated ? "take it offline" : "simulate it"
                }`}
              >
                <input
                  type="checkbox"
                  checked={node.simulated}
                  onChange={(event) =>
                    onSetNodeRole(
                      bus.index,
                      node.name,
                      (event.target as HTMLInputElement).checked,
                    )
                  }
                />
                {node.name}
                {node.entries > 0 && <em>{node.entries}</em>}
              </label>
            ))}
          </div>
        </div>
      )}

      {attached ? (
        <div class="bus-attached">
          <span class="attach-dot" />
          <strong>
            {attached.driver} ch {attached.adapter}
          </strong>
          <span>
            {attached.kbps} kbit/s
            {attached.fd ? " · FD" : ""}
            {attached.canTx ? " · TX" : " · RX only"}
          </span>
          {attached.txFail && (
            <span class="attach-warn">
              TX refused {attached.txFail.count}×:{" "}
              {attached.txFail.reason}
            </span>
          )}
          <span class="spacer" />
          <button type="button" onClick={() => onDetach(bus.index)}>
            Detach
          </button>
        </div>
      ) : (
        <div class="bus-attach">
          <select
            id={`bus-attach-${bus.index}`}
            value={channelChoice}
            disabled={channels.length === 0 || loading}
            title={
              channels.length === 0
                ? "Plug in the adapter, then use Refresh hardware"
                : "Pick the hardware channel for this bus"
            }
            onChange={(event) =>
              setChannelChoice((event.target as HTMLSelectElement).value)
            }
          >
            <option value="">
              {channels.length === 0
                ? "No CAN hardware found"
                : "Select a hardware channel…"}
            </option>
            {channels.map((channel) => (
              <option key={channelKey(channel)} value={channelKey(channel)}>
                {channelLabel(channel)}
              </option>
            ))}
          </select>
          <button
            type="button"
            class="primary"
            disabled={!selected || loading}
            title={
              selected
                ? "Attach this channel using the configured rates"
                : channels.length === 0
                  ? "No adapter found; plug it in and use Refresh hardware"
                  : "Select a hardware channel first"
            }
            onClick={() => {
              if (selected) {
                setChannelChoice(channelKey(selected));
                onAttach(bus.index, selected.driver, selected.index);
              }
            }}
          >
            Attach
          </button>
          <span class="hint">
            {selected
              ? "Uses this bus's configured arbitration/FD rates."
              : channels.length === 0
                ? "Plug in the adapter, then use Refresh hardware."
                : "Pick a hardware channel above, then Attach."}
          </span>
        </div>
      )}
    </section>
  );
}

export function BusesModal({
  buses,
  projectFolder,
  realBus,
  wireLocked,
  hardware,
  loading,
  error,
  onRefresh,
  onAddBus,
  onRemoveBus,
  onRenameBus,
  onSetRates,
  onAddDescription,
  onRemoveDescription,
  arxmlScan,
  onScanArxml,
  onSetNodeRole,
  onRemoveFr,
  onRemoveEth,
  onAttach,
  onDetach,
  onAttachFr,
  onDetachFr,
  onAttachEth,
  onDetachEth,
  onSetReal,
  pendingDescription,
  onClearPendingDescription,
  onDropDescription,
  onClose,
}: Props) {
  const [addOpen, setAddOpen] = useState(false);
  const [addPos, setAddPos] = useState({ x: 0, y: 0 });
  const [selected, setSelected] = useState<string | null>(null);
  const [busQuery, setBusQuery] = useState("");
  const [bindError, setBindError] = useState<string | null>(null);
  const [descriptionError, setDescriptionError] = useState<string | null>(
    null,
  );
  const [scanTimedOut, setScanTimedOut] = useState(false);
  const scannedPath = useRef<string | null>(null);
  const [confirm, setConfirm] = useState<{
    title: string;
    message: string;
    action: () => void;
  } | null>(null);
  const [rowMenu, setRowMenu] = useState<string | null>(null);
  const [menuPos, setMenuPos] = useState({ top: 0, left: 0 });
  const selectedBus = buses.find((bus) => busKey(bus) === selected) ?? null;
  const selectedCanBus = selectedBus?.kind === "can" ? selectedBus : null;
  const selectedFrBus = selectedBus?.kind === "flexray" ? selectedBus : null;
  const selectedEthBus = selectedBus?.kind === "ethernet" ? selectedBus : null;
  const pendingScanned =
    pendingDescription?.kind === "arxml" &&
    arxmlScan?.path === pendingDescription.path
      ? arxmlScan
      : null;
  const pendingClusters =
    pendingScanned && selectedBus
      ? pendingScanned.clusters.filter(
          (cluster) => cluster.kind === selectedBus.kind,
        )
      : [];
  const pendingBusError =
    !pendingDescription || !selectedBus
      ? ""
      : pendingDescription.kind === "dbc" && selectedBus.kind !== "can"
        ? "DBC files can only bind to a CAN bus."
        : pendingDescription.kind === "fibex" && selectedBus.kind === "can"
          ? "FIBEX binds to a FlexRay or Ethernet bus."
          : "";
  const pendingCanBind =
    Boolean(pendingDescription && selectedBus) &&
    !pendingBusError &&
    (pendingDescription?.kind === "dbc" ||
      pendingDescription?.kind === "fibex" ||
      (pendingScanned !== null && pendingClusters.length === 1));
  const busNeedle = busQuery.trim().toLowerCase();
  const visibleBuses = busNeedle
    ? buses.filter(
        (bus) =>
          bus.name.toLowerCase().includes(busNeedle) ||
          bus.kind.toLowerCase().includes(busNeedle) ||
          (bus.source ?? "").toLowerCase().includes(busNeedle),
      )
    : buses;

  const dropDescription = async (file: File) => {
    setBindError(null);
    setDescriptionError(null);
    try {
      await onDropDescription(file);
    } catch (error) {
      setBindError(error instanceof Error ? error.message : String(error));
    }
  };

  const finishPending = () => {
    setBindError(null);
    setDescriptionError(null);
    setScanTimedOut(false);
    onClearPendingDescription();
  };

  const bindPendingCluster = (cluster: string) => {
    if (!pendingDescription || !selectedBus) return;
    onAddDescription(
      selectedBus.index,
      selectedBus.kind,
      pendingDescription.path,
      cluster,
    );
    finishPending();
  };

  const bindPending = () => {
    if (!pendingDescription || !selectedBus) return;
    if (pendingBusError) {
      setBindError(pendingBusError);
      return;
    }
    if (pendingDescription.kind === "dbc") {
      onAddDescription(selectedBus.index, "can", pendingDescription.path);
      finishPending();
      return;
    }
    if (pendingDescription.kind === "fibex") {
      onAddDescription(
        selectedBus.index,
        selectedBus.kind,
        pendingDescription.path,
      );
      finishPending();
      return;
    }
    if (!pendingScanned) {
      if (scanTimedOut) {
        setBindError("Could not scan this ARXML; see the status line.");
      }
      return;
    }
    if (pendingClusters.length === 1) {
      bindPendingCluster(pendingClusters[0].name);
    } else if (pendingClusters.length === 0) {
      setBindError(
        `This ARXML declares no ${busKindLabel(selectedBus.kind)} cluster for ${selectedBus.name}.`,
      );
    }
  };

  const pendingCopy = !pendingDescription
    ? ""
    : !selectedBus
      ? "Add a bus below, then bind this file."
      : pendingBusError
        ? pendingBusError
        : pendingDescription.kind === "arxml"
          ? !pendingScanned
            ? scanTimedOut
              ? "Scan did not finish. See the status line for the reason."
              : `Scanning ${busKindLabel(selectedBus.kind)} clusters…`
            : pendingClusters.length === 0
              ? `No ${busKindLabel(selectedBus.kind)} cluster in this ARXML. Select another bus or add one.`
              : pendingClusters.length > 1
                ? `Choose a ${busKindLabel(selectedBus.kind)} cluster to bind to ${selectedBus.name}:`
                : `Bind to ${selectedBus.name}?`
          : `Bind to ${selectedBus.name}?`;

  const wireFor = (bus: Bus) => {
    if (bus.kind === "can") {
      const attachment = bus.can?.attached;
      if (!attachment) {
        return { text: "—", cls: "none", title: "No adapter attached" };
      }
      return {
        text: `${attachment.driver} ch${attachment.adapter} · ${
          attachment.canTx ? "TX" : "RX"
        }${realBus ? "" : " · off"}`,
        cls: realBus ? "live" : "off",
        title: realBus
          ? "Attached adapter is on the wire"
          : "Adapter configured; Bus mode is Local only",
      };
    }
    if (bus.kind === "flexray") {
      const detail = bus.flexray;
      if (!detail?.attached) {
        return { text: "—", cls: "none", title: "No FlexRay port attached" };
      }
      return {
        text: `V ch${detail.channel}${realBus ? "" : " · off"}`,
        cls: realBus ? "live" : "off",
        title: realBus
          ? "Attached FlexRay port is on the wire"
          : "Port configured; Bus mode is Local only",
      };
    }
    if (bus.ethernet?.attached) {
      return {
        text: `Live${realBus ? "" : " · off"}`,
        cls: realBus ? "live" : "off",
        title: realBus
          ? `Live port: ${bus.ethernet.attached}`
          : `Port configured (${bus.ethernet.attached}); Bus mode is Local only`,
      };
    }
    return {
      text: "session",
      cls: "none",
      title: "No live Ethernet port; frames stay in this session",
    };
  };

  useEffect(() => {
    if (buses.length === 0) {
      setSelected(null);
      return;
    }
    if (!buses.some((bus) => busKey(bus) === selected)) {
      setSelected(busKey(buses[0]));
    }
  }, [buses, selected]);

  const selectBus = (bus: Bus) => {
    const key = busKey(bus);
    setSelected(key);
    setRowMenu(null);
    setTimeout(() => {
      const id = bus.kind === "can" ? `bus-card-${bus.index}` : `proto-${key}`;
      document.getElementById(id)?.scrollIntoView({ block: "nearest" });
    }, 0);
  };

  useEffect(() => {
    setBindError(null);
    setScanTimedOut(false);
    if (!pendingDescription) {
      scannedPath.current = null;
      return;
    }
    if (pendingDescription.kind === "dbc") {
      if (selectedBus?.kind !== "can") {
        const canBus = buses.find((bus) => bus.kind === "can");
        if (canBus) setSelected(busKey(canBus));
      }
      return;
    }
    if (pendingDescription.kind === "fibex" && selectedBus?.kind === "can") {
      const target = buses.find((bus) => bus.kind !== "can");
      if (target) setSelected(busKey(target));
      return;
    }
    if (
      pendingDescription.kind === "arxml" &&
      scannedPath.current !== pendingDescription.path
    ) {
      scannedPath.current = pendingDescription.path;
      onScanArxml(pendingDescription.path);
    }
  }, [pendingDescription]);

  useEffect(() => {
    if (!pendingDescription || pendingDescription.kind !== "arxml") return;
    if (arxmlScan?.path === pendingDescription.path) return;
    const timer = window.setTimeout(() => setScanTimedOut(true), 4_000);
    return () => window.clearTimeout(timer);
  }, [pendingDescription, arxmlScan?.path]);

  useEffect(() => {
    const close = (event: KeyboardEvent) => {
      if (
        event.key === "Escape" &&
        !fileBrowserOpen() &&
        !document.querySelector(".row-menu")
      ) {
        onClose();
      }
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [onClose]);

  const channels = hardware?.channels ?? [];
  const frChannels = hardware?.frChannels ?? [];
  const ethChannels = hardware?.ethChannels ?? [];
  const attachedCount = buses.filter(
    (bus) =>
      bus.can?.attached ||
      bus.flexray?.attached ||
      bus.ethernet?.attached,
  ).length;

  const askRemove = (title: string, message: string, action: () => void) =>
    setConfirm({ title, message, action });

  return (
    <>
    <div class="modal-backdrop" onMouseDown={onClose}>
      <div
        class="buses-modal"
        role="dialog"
        aria-modal="true"
        aria-label="Buses and hardware"
        onMouseDown={(event) => event.stopPropagation()}
        onDragOver={(event) => {
          if (event.dataTransfer?.types.includes("Files")) {
            event.preventDefault();
          }
        }}
        onDrop={(event) => {
          const file = event.dataTransfer?.files?.[0];
          if (!file) return;
          event.preventDefault();
          event.stopPropagation();
          void dropDescription(file);
        }}
      >
        <ModalHeader title="Buses" onClose={onClose}>
          <span>
            {buses.length} bus{buses.length === 1 ? "" : "es"} ·{" "}
            {attachedCount} attached
          </span>
          <input
              class="bus-filter"
              type="search"
              value={busQuery}
              placeholder="Filter buses…"
              aria-label="Filter buses"
              onInput={(event) =>
                setBusQuery((event.target as HTMLInputElement).value)
              }
            />
            <button
              type="button"
              aria-haspopup="menu"
              aria-expanded={addOpen}
              onClick={(event) => {
                const rect = (
                  event.currentTarget as HTMLButtonElement
                ).getBoundingClientRect();
                setAddPos({ x: rect.left, y: rect.bottom + 4 });
                setAddOpen((open) => !open);
              }}
            >
              Add bus
            </button>
            {addOpen && (
              <ContextMenu
                x={addPos.x}
                y={addPos.y}
                label="Add bus"
                zIndex={120}
                items={[
                  {
                    label: "CAN bus",
                    onSelect: () => onAddBus("can"),
                  },
                  {
                    label: "FlexRay bus",
                    onSelect: () => onAddBus("flexray"),
                  },
                  {
                    label: "Ethernet bus",
                    onSelect: () => onAddBus("ethernet"),
                  },
                ]}
                onClose={() => setAddOpen(false)}
              />
            )}
        </ModalHeader>

        {pendingDescription && (
          <section
            class="bus-drop-bind"
            role="status"
            aria-label="Dropped description"
          >
            <div class="bus-drop-copy">
              <strong>{pendingDescription.name}</strong>
              <span>{pendingCopy}</span>
              {(bindError || descriptionError) && (
                <em class="bus-drop-error" role="alert">
                  {bindError || descriptionError}
                </em>
              )}
            </div>
            <div class="bus-drop-actions">
              {pendingDescription.kind === "arxml" &&
              pendingScanned &&
              pendingClusters.length > 1 ? (
                pendingClusters.map((cluster) => (
                  <button
                    type="button"
                    class="mini primary"
                    key={cluster.name}
                    title={`Bind ${cluster.name} to ${selectedBus?.name ?? "this bus"}`}
                    onClick={() => bindPendingCluster(cluster.name)}
                  >
                    {cluster.name}
                  </button>
                ))
              ) : (
                <button
                  type="button"
                  class="mini primary"
                  disabled={!pendingCanBind}
                  title={
                    !selectedBus
                      ? "Add and select a bus first"
                      : pendingBusError ||
                        (pendingDescription.kind === "arxml" && !pendingScanned
                          ? "Scanning clusters…"
                          : "")
                  }
                  onClick={bindPending}
                >
                  Bind to {selectedBus?.name ?? "bus"}
                </button>
              )}
              <button type="button" class="mini" onClick={finishPending}>
                Dismiss
              </button>
            </div>
          </section>
        )}
        {!pendingDescription && (bindError || descriptionError) && (
          <div class="bus-drop-error-strip" role="alert">
            <span>{bindError || descriptionError}</span>
            <button
              type="button"
              class="mini"
              onClick={() => {
                setBindError(null);
                setDescriptionError(null);
              }}
            >
              Dismiss
            </button>
          </div>
        )}

        {buses.length > 0 && (
          <section class="buses-clusters" aria-label="Buses">
            <table>
              <thead>
                <tr>
                  <th>Kind</th>
                  <th>Bus</th>
                  <th>Frames</th>
                  <th>Wire</th>
                  <th>Source</th>
                  <th aria-label="Actions" />
                </tr>
              </thead>
              <tbody>
                {visibleBuses.map((bus) => {
                  const key = busKey(bus);
                  const isSelected = key === selected;
                  return (
                    <tr
                      key={key}
                      class={isSelected ? "selected" : ""}
                      tabIndex={0}
                      aria-selected={isSelected}
                      title={`cluster #${bus.id}`}
                      onClick={() => selectBus(bus)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter" || event.key === " ") {
                          event.preventDefault();
                          selectBus(bus);
                        }
                      }}
                    >
                      <td>
                        {bus.kind === "flexray"
                          ? "FlexRay"
                          : bus.kind === "ethernet"
                            ? "Ethernet"
                            : "CAN"}
                      </td>
                      <td>
                        {bus.name}
                        {slotLabel(bus) !== bus.name && (
                          <span class="cluster-slot">{slotLabel(bus)}</span>
                        )}
                      </td>
                      <td>{bus.frames}</td>
                      <td
                        class={`wire ${wireFor(bus).cls}`}
                        title={wireFor(bus).title}
                      >
                        {wireFor(bus).text}
                      </td>
                      <td title={bus.source}>{fileName(bus.source)}</td>
                      <td class="row-actions">
                        <button
                          type="button"
                          class="row-menu-button"
                          aria-haspopup="menu"
                          aria-expanded={rowMenu === key}
                          aria-label={`Actions for ${bus.name}`}
                          onClick={(event) => {
                            event.stopPropagation();
                            setSelected(key);
                            const rect = (
                              event.currentTarget as HTMLButtonElement
                            ).getBoundingClientRect();
                            setMenuPos({
                              top: rect.bottom + 2,
                              left: Math.max(8, rect.right - 140),
                            });
                            setRowMenu(rowMenu === key ? null : key);
                          }}
                        >
                          ⋯
                        </button>
                        {rowMenu === key && (
                          <ContextMenu
                            x={menuPos.left}
                            y={menuPos.top}
                            label="Bus actions"
                            zIndex={120}
                            items={[
                              ...(bus.kind === "can"
                                ? [
                                    {
                                      label: "Rename",
                                      onSelect: () =>
                                        document
                                          .getElementById(
                                            `bus-name-${bus.index}`,
                                          )
                                          ?.focus(),
                                    },
                                    {
                                      label: "Attach…",
                                      onSelect: () =>
                                        document
                                          .getElementById(
                                            `bus-attach-${bus.index}`,
                                          )
                                          ?.focus(),
                                    },
                                  ]
                                : []),
                              {
                                label: "Remove",
                                danger: true,
                                onSelect: () => {
                                  const message =
                                    bus.kind === "can"
                                      ? `Remove ${bus.name}? Its attachments, signals and trace rows for this bus are removed.`
                                      : `Remove ${bus.name}?`;
                                  askRemove("Remove bus", message, () => {
                                    if (bus.kind === "can") onRemoveBus(bus.index);
                                    else if (bus.kind === "flexray")
                                      onRemoveFr(bus.index);
                                    else onRemoveEth(bus.index);
                                  });
                                },
                              },
                            ]}
                            onClose={() => setRowMenu(null)}
                          />
                        )}
                      </td>
                    </tr>
                  );
                })}
                {visibleBuses.length === 0 && (
                  <tr>
                    <td colSpan={6} class="clusters-empty">
                      No buses match “{busQuery.trim()}”.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
            <p class="clusters-hint">
              Select a bus to edit its rates, description and hardware attachment.
            </p>
          </section>
        )}

        <div class="buses-tools">
          <div class="wire-mode" role="group" aria-label="Bus mode">
            <span>Bus mode</span>
            <button
              type="button"
              class={`mini ${realBus ? "on" : ""}`}
              disabled={wireLocked || attachedCount === 0}
              title={
                wireLocked
                  ? "Replay is wire-free; switch Run mode to Simulation first"
                  : attachedCount === 0
                    ? "Attach an adapter first"
                    : "Use attached adapters on the wire"
              }
              onClick={() => onSetReal(true)}
            >
              Real bus
            </button>
            <button
              type="button"
              class={`mini ${!realBus ? "on" : ""}`}
              disabled={wireLocked}
              title={
                wireLocked
                  ? "Replay is wire-free; switch Run mode to Simulation first"
                  : "Keep adapters attached but parked; session traffic only"
              }
              onClick={() => onSetReal(false)}
            >
              Local only
            </button>
          </div>
          <span class="hint">
            {wireLocked
              ? "Replay is wire-free; switch Run mode to Simulation to change Bus mode."
              : realBus
                ? "Attached adapters receive and transmit on the wire."
                : "Adapters stay parked; generators run in this session only."}
          </span>
          <button
            type="button"
            class="hw-refresh"
            disabled={loading}
            onClick={onRefresh}
            title="Re-enumerate hardware channels"
          >
            Refresh hardware
          </button>
          <span class={`hw-state ${error ? "bad" : ""}`}>
            {loading
              ? "Probing hardware…"
              : error
                ? error
                : `${channels.length} CAN · ${frChannels.length} FR · ${ethChannels.length} Ethernet hardware channels`}
          </span>
        </div>

        <div class="buses-body">
          {buses.length === 0 && (
            <div class="empty">
              <strong>No buses in this session</strong>
              <span>Add a bus or load a project.</span>
            </div>
          )}
          {selectedCanBus && (
            <BusCard
              key={selectedCanBus.index}
              bus={selectedCanBus}
              channels={channels}
              projectFolder={projectFolder}
              realBus={realBus}
              loading={loading}
              onAttach={onAttach}
              onDetach={onDetach}
              onRemove={(index) => {
                const target = buses.find((entry) => entry.index === index);
                if (!target) return;
                askRemove(
                  "Remove bus",
                  `Remove ${target.name}? Its attachments, signals and trace rows for this bus are removed.`,
                  () => onRemoveBus(index),
                );
              }}
              onRename={onRenameBus}
              onSetRates={onSetRates}
              scan={arxmlScan}
              onScan={onScanArxml}
              onAddDescription={onAddDescription}
              onRemoveDescription={onRemoveDescription}
              onSetNodeRole={onSetNodeRole}
              onError={setDescriptionError}
            />
          )}

          {selectedFrBus && (
          <section class="bus-proto">
            <h3>FlexRay</h3>
            <div
              class={`proto-row${selected === busKey(selectedFrBus) ? " selected" : ""}`}
              id={`proto-${busKey(selectedFrBus)}`}
              onClick={() => setSelected(busKey(selectedFrBus))}
            >
              <strong>{selectedFrBus.name}</strong>
              <span>{selectedFrBus.flexray?.cluster || "unnamed cluster"}</span>
              <em>{selectedFrBus.frames} frames</em>
              {selectedFrBus.flexray?.attached ? (
                <>
                  <em class="fr-watch" title="Attached Vector FlexRay port">
                    ch{selectedFrBus.flexray.channel}
                  </em>
                  <button
                    type="button"
                    class="mini"
                    onClick={() => onDetachFr(selectedFrBus.index)}
                  >
                    Detach
                  </button>
                </>
              ) : (
                <select
                  class="fr-attach"
                  value=""
                  disabled={frChannels.length === 0}
                  title={
                    frChannels.length
                      ? "Attach this FlexRay port"
                      : hardware?.frError || "No Vector FlexRay channel found"
                  }
                  onChange={(event) => {
                    const index = Number(
                      (event.target as HTMLSelectElement).value,
                    );
                    if (Number.isFinite(index)) onAttachFr(selectedFrBus.index, index);
                  }}
                >
                  <option value="">
                    {frChannels.length ? "Attach port…" : "No FR port"}
                  </option>
                  {frChannels.map((channel) => (
                    <option
                      key={`${channel.driver}:${channel.index}`}
                      value={channel.index}
                    >
                      [V] ch{channel.index}: {channel.name}
                      {channel.detail ? ` · ${channel.detail}` : ""}
                    </option>
                  ))}
                </select>
              )}
              <button
                type="button"
                class="bus-remove"
                onClick={() =>
                  askRemove(
                    "Remove bus",
                    `Remove ${selectedFrBus.name}?`,
                    () => onRemoveFr(selectedFrBus.index),
                  )
                }
              >
                Remove bus
              </button>
              <DescriptionList
                bus={selectedFrBus.index}
                kind="flexray"
                descriptions={selectedFrBus.descriptions}
                scan={arxmlScan}
                onScan={onScanArxml}
                onAdd={onAddDescription}
                onRemove={onRemoveDescription}
                onError={setDescriptionError}
                accept=".xml,.arxml,.fibex"
                allowCluster
                initialPath={projectFolder}
              />
            </div>
          </section>
          )}

          {selectedEthBus && (
          <section class="bus-proto">
            <h3>Ethernet</h3>
            <div
              class={`proto-row${selected === busKey(selectedEthBus) ? " selected" : ""}`}
              id={`proto-${busKey(selectedEthBus)}`}
              onClick={() => setSelected(busKey(selectedEthBus))}
            >
              <strong>{selectedEthBus.name}</strong>
              <span>
                {selectedEthBus.ethernet?.clusters ?? 0} clusters ·{" "}
                {selectedEthBus.frames} frames ·{" "}
                {selectedEthBus.ethernet?.pdus ?? 0} PDUs ·{" "}
                {selectedEthBus.ethernet?.endpoints ?? 0} endpoints
              </span>
              <button
                type="button"
                class="bus-remove"
                onClick={() =>
                  askRemove(
                    "Remove bus",
                    `Remove ${selectedEthBus.name}?`,
                    () => onRemoveEth(selectedEthBus.index),
                  )
                }
              >
                Remove bus
              </button>
              <div class="eth-live">
                <select
                  value=""
                  onChange={(event) => {
                    const device = (event.target as HTMLSelectElement).value;
                    if (device) onAttachEth(selectedEthBus.index, device);
                  }}
                  title={
                    hardware?.ethError
                      ? hardware.ethError
                      : "Npcap interfaces; attaching starts live capture"
                  }
                >
                  <option value="">Live port…</option>
                  {(hardware?.ethChannels ?? []).map((channel) => (
                    <option value={channel.device} key={channel.device}>
                      {channel.name}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  disabled={!selectedEthBus.ethernet?.attached}
                  title={
                    selectedEthBus.ethernet?.attached
                      ? "Detach the live Npcap port from this Ethernet bus"
                      : "No live port is attached"
                  }
                  onClick={() => onDetachEth(selectedEthBus.index)}
                >
                  Detach
                </button>
                <span class="eth-live-state" title={selectedEthBus.ethernet?.attached ?? ""}>
                  {selectedEthBus.ethernet?.attached
                    ? `Attached: ${selectedEthBus.ethernet.attached}`
                    : "No live port"}
                </span>
                {hardware?.ethError && (
                  <span class="attach-warn">{hardware.ethError}</span>
                )}
              </div>
              {selectedEthBus.frames === 0 &&
                (selectedEthBus.ethernet?.pdus ?? 0) > 0 && (
                  <p class="clusters-hint">
                    PDU-only ARXML: frame decode is unavailable; PDUs and
                    endpoints are listed as database objects.
                  </p>
                )}
              {(selectedEthBus.ethernet?.pdus ?? 0) > 0 && (
                <details class="eth-db">
                  <summary>
                    Database: {selectedEthBus.ethernet?.pdus ?? 0} PDUs ·{" "}
                    {selectedEthBus.ethernet?.endpoints ?? 0} endpoints
                  </summary>
                  <div class="eth-db-grid">
                    <section>
                      <h4>PDUs</h4>
                      <ul>
                        {(selectedEthBus.ethernet?.pduNames ?? [])
                          .slice(0, 40)
                          .map((name) => (
                            <li key={name} class="mono">
                              {name}
                            </li>
                          ))}
                      </ul>
                    </section>
                    <section>
                      <h4>Endpoints</h4>
                      <ul>
                        {(selectedEthBus.ethernet?.endpointList ?? [])
                          .slice(0, 40)
                          .map((endpoint) => (
                            <li
                              key={`${endpoint.name}:${endpoint.ip}:${endpoint.port}`}
                              title={endpoint.connector}
                            >
                              <span class="mono">{endpoint.name}</span>
                              <span class="eth-endpoint">
                                {endpoint.pdu ? `${endpoint.pdu} · ` : ""}
                                {endpoint.protocol} {endpoint.ip || "—"}:
                                {endpoint.port}
                              </span>
                            </li>
                          ))}
                      </ul>
                    </section>
                  </div>
                </details>
              )}
              <DescriptionList
                bus={selectedEthBus.index}
                kind="ethernet"
                descriptions={selectedEthBus.descriptions}
                scan={arxmlScan}
                onScan={onScanArxml}
                onAdd={onAddDescription}
                onRemove={onRemoveDescription}
                onError={setDescriptionError}
                accept=".arxml,.xml,.fibex"
                allowCluster
                initialPath={projectFolder}
              />
            </div>
          </section>
          )}

        </div>

        <p class="hint picker-hint">
          Add/remove, names, rates and database paths are host-side edits. Removing a
          bus stops measurement and may remap the remaining CAN channels.
        </p>
      </div>
    </div>
    {confirm && (
      <ConfirmDialog
        title={confirm.title}
        message={confirm.message}
        danger
        onConfirm={() => {
          confirm.action();
          setConfirm(null);
        }}
        onClose={() => setConfirm(null)}
      />
    )}
    </>
  );
}
