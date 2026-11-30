import { useEffect, useState } from "preact/hooks";
import { finalBand } from "../bands";
import type { BandSet, ValueRow } from "../types";
import { BandSetPicker } from "./BandSetPicker";
import { ModalHeader } from "./ModalHeader";

interface Props {
  row: ValueRow;
  bandSets: BandSet[];
  onApply: (
    digits: number,
    bands: ValueRow["bands"],
    bandSetId: string | null,
    layout: ValueRow["layout"],
    bar: ValueRow["bar"],
  ) => void;
  onClose: () => void;
}

/** Right-click a Values row: tile/row, bar, decimals and colour bands. */
export function ValueRowModal({ row, bandSets, onApply, onClose }: Props) {
  const [digits, setDigits] = useState(row.digits);
  const [bandSetId, setBandSetId] = useState(row.bandSetId ?? "");
  const [layout, setLayout] = useState(row.layout);
  const [bar, setBar] = useState(row.bar);

  useEffect(() => {
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [onClose]);

  const error = "";

  return (
    <div class="modal-backdrop" onMouseDown={onClose}>
      <div
        class="state-rule-modal"
        role="dialog"
        aria-modal="true"
        aria-label="Values row"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <ModalHeader
          title={`Values row — ${row.label} · ${row.bus}${
            row.unit ? ` · ${row.unit}` : ""
          }`}
          onClose={onClose}
        />
        <div class="state-rule-body">
          <div class="monitor-style-row">
            <span>Layout</span>
            <button
              type="button"
              class={`mini monitor-style-button ${layout === "tile" ? "on" : ""}`}
              aria-pressed={layout === "tile"}
              onClick={() => setLayout("tile")}
            >
              Tile
            </button>
            <button
              type="button"
              class={`mini monitor-style-button ${layout === "row" ? "on" : ""}`}
              aria-pressed={layout === "row"}
              onClick={() => setLayout("row")}
            >
              Row
            </button>
          </div>
          <div class="monitor-style-row">
            <span>Bar</span>
            {(["none", "range", "bands"] as const).map((value) => (
              <button
                key={value}
                type="button"
                class={`mini monitor-style-button ${bar === value ? "on" : ""}`}
                aria-pressed={bar === value}
                onClick={() => setBar(value)}
              >
                {value === "none" ? "None" : value === "range" ? "Range" : "Bands"}
              </button>
            ))}
          </div>
          <p class="hint">
            Pick a project BandSet for this row's colour, or keep the numeric
            value. Edit sets in Variables → Band sets.
          </p>
          <div class="monitor-style-row">
            <span>Bands</span>
            <BandSetPicker
              value={bandSetId}
              ariaLabel="Bands"
              choices={[
                { value: "", label: "No bands" },
                ...bandSets.map((set) => ({
                  value: set.id,
                  label: set.name,
                  hint: set.id,
                })),
              ]}
              onChange={setBandSetId}
            />
          </div>
          <div class="monitor-style-row">
            <span>Decimals</span>
            {[0, 1, 2, 3].map((value) => (
              <button
                key={value}
                type="button"
                class={`mini monitor-style-button ${
                  digits === value ? "on" : ""
                }`}
                aria-pressed={digits === value}
                onClick={() => setDigits(value)}
              >
                {value}
              </button>
            ))}
          </div>
          {error && <span class="sv-error">{error}</span>}
          <div class="state-rule-actions">
            <span class="spacer" />
            <button type="button" onClick={onClose}>
              Cancel
            </button>
            <button
              type="button"
              class="primary"
              disabled={!!error}
              onClick={() => {
                const chosen = bandSets.find((set) => set.id === bandSetId);
                onApply(
                  digits,
                  chosen?.bands ?? [finalBand()],
                  bandSetId || null,
                  layout,
                  bar,
                );
              }}
            >
              Apply
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
