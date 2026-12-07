import { useEffect, useState } from "preact/hooks";
import { ModalHeader } from "./ModalHeader";

/// Decimal units, matching the settings and the backend's status line. Using
/// MiB here made the default 1 GB budget read as "954 MB".
const MB = 1_000_000;
const PRESETS_MB = [
  512, 1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 64_000,
];

function mbText(mb: number): string {
  return mb >= 1000 && mb % 1000 === 0 ? `${mb / 1000} GB` : `${mb} MB`;
}

interface Props {
  bytes: number;
  onApply: (bytes: number) => void;
  onClose: () => void;
}

/// Advanced Setup control for the shared signal-history budget. Presets are
/// the only choices: the backend clamps the same range and an arbitrary
/// text field made the dialog heavier than the decision deserves.
export function HistoryBudgetModal({ bytes, onApply, onClose }: Props) {
  const currentMb = Math.round(bytes / MB);
  const options = PRESETS_MB.includes(currentMb)
    ? PRESETS_MB
    : [...PRESETS_MB, currentMb].sort((a, b) => a - b);
  const [selectedMb, setSelectedMb] = useState(currentMb);
  useEffect(() => {
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [onClose]);

  const selectedBytes = selectedMb * MB;
  const selectedSamples = Math.floor(selectedBytes / 16);

  return (
    <div class="modal-backdrop" onMouseDown={onClose}>
      <div
        class="history-budget-modal"
        role="dialog"
        aria-modal="true"
        aria-label="History memory"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <ModalHeader title="History memory" onClose={onClose} />
        <div class="history-budget-body">
          <p class="history-budget-copy">
            Shared by every plotted signal. Raising it lets a long run keep
            more samples; lowering it drops the oldest samples immediately.
          </p>
          <p class="history-budget-current">
            Current: <strong>{mbText(currentMb)}</strong> ·{" "}
            {Math.floor(bytes / 16).toLocaleString()} samples
          </p>
          <div class="history-budget-presets">
            {options.map((mb) => (
              <button
                key={mb}
                type="button"
                class={selectedMb === mb ? "on" : ""}
                onClick={() => setSelectedMb(mb)}
              >
                {mbText(mb)}
              </button>
            ))}
          </div>
          <p class="history-budget-current">
            {selectedSamples.toLocaleString()} samples shared by all signals
          </p>
          <div class="export-actions">
            <button type="button" onClick={onClose}>
              Cancel
            </button>
            <button
              type="button"
              class="primary"
              onClick={() => onApply(selectedBytes)}
            >
              Apply
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
