import type { ComponentChildren } from "preact";
import { useEffect } from "preact/hooks";
import { ModalHeader } from "./ModalHeader";

interface Props {
  title: string;
  message: ComponentChildren;
  error?: string;
  busy?: boolean;
  saveLabel?: string;
  discardLabel?: string;
  onSave: () => void;
  onDiscard: () => void;
  onCancel: () => void;
}

/// Three-way guard for actions that would replace the current project:
/// save first, discard the pending edits, or cancel the action.
export function UnsavedDialog({
  title,
  message,
  error,
  busy = false,
  saveLabel = "Save and continue",
  discardLabel = "Discard and continue",
  onSave,
  onDiscard,
  onCancel,
}: Props) {
  useEffect(() => {
    const close = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (!busy) onCancel();
    };
    window.addEventListener("keydown", close, true);
    return () => window.removeEventListener("keydown", close, true);
  }, [busy, onCancel]);

  return (
    <div
      class="modal-backdrop"
      onMouseDown={() => {
        if (!busy) onCancel();
      }}
    >
      <div
        class="confirm-modal"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onMouseDown={(event) => event.stopPropagation()}
      >
        <ModalHeader title={title} onClose={onCancel} showClose={false} />
        <div class="confirm-body">
          {message}
          {error && (
            <div class="confirm-error" role="alert">
              {error}
            </div>
          )}
        </div>
        <footer class="confirm-actions">
          <button type="button" disabled={busy} onClick={onCancel}>
            Cancel
          </button>
          <button
            type="button"
            class="danger"
            disabled={busy}
            onClick={onDiscard}
          >
            {discardLabel}
          </button>
          <button
            type="button"
            class="primary"
            disabled={busy}
            onClick={onSave}
          >
            {busy ? "Saving…" : saveLabel}
          </button>
        </footer>
      </div>
    </div>
  );
}
