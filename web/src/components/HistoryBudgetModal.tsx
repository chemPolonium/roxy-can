import { useEffect, useState } from "preact/hooks";
import { ModalHeader } from "./ModalHeader";

/// Decimal units, matching the settings and the backend's status line. Using
/// MiB here made the default 1 GB budget read as "954 MB".
const MB = 1_000_000;
const MIN_MB = 64;
const MAX_MB = 64_000;
const PRESETS_MB = [512, 1000, 2000, 4000, 8000, 16_000];

function mbText(mb: number): string {
  return mb >= 1000 && mb % 1000 === 0 ? `${mb / 1000} GB` : `${mb} MB`;
}

interface Props {
  bytes: number;
  onApply: (bytes: number) => void;
  onClose: () => void;
}

/// Advanced Setup control for the shared signal-history budget. The backend
/// clamps the same range; this panel keeps a bad entry next to the field
/// instead of silently accepting it.
export function HistoryBudgetModal({ bytes, onApply, onClose }: Props) {
  const currentMb = Math.round(bytes / MB);
  const [draft, setDraft] = useState(String(currentMb));
  const [error, setError] = useState("");
  useEffect(() => {
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [onClose]);

  const parsed = Number(draft);
  const valid =
    Number.isInteger(parsed) && parsed >= MIN_MB && parsed <= MAX_MB;
  const draftBytes = valid ? parsed * MB : 0;
  const currentSamples = Math.floor(bytes / 16);
  const draftSamples = Math.floor(draftBytes / 16);

  const apply = () => {
    if (!valid) {
      setError(
        `Enter a whole number between ${MIN_MB.toLocaleString()} and ${MAX_MB.toLocaleString()} MB.`,
      );
      return;
    }
    onApply(draftBytes);
  };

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
            {currentSamples.toLocaleString()} samples
          </p>
          <div class="history-budget-presets">
            {PRESETS_MB.map((mb) => (
              <button
                key={mb}
                type="button"
                class={parsed === mb ? "on" : ""}
                onClick={() => {
                  setDraft(String(mb));
                  setError("");
                }}
              >
                {mbText(mb)}
              </button>
            ))}
          </div>
          <label class="history-budget-field">
            <span>Budget (MB)</span>
            <input
              type="number"
              min={MIN_MB}
              max={MAX_MB}
              step={1}
              value={draft}
              onInput={(event) => {
                setDraft((event.target as HTMLInputElement).value);
                setError("");
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter") apply();
              }}
            />
          </label>
          {valid && (
            <p class="history-budget-current">
              {draftSamples.toLocaleString()} samples shared by all signals
            </p>
          )}
          {error && (
            <p class="history-budget-error" role="alert">
              {error}
            </p>
          )}
          <div class="export-actions">
            <button type="button" onClick={onClose}>
              Cancel
            </button>
            <button type="button" class="primary" onClick={apply}>
              Apply
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
