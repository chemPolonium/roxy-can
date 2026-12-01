import { useState } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { copyText } from "../clipboard";

interface Props {
  text: string;
  title: string;
  ariaLabel: string;
  children: ComponentChildren;
  disabled?: boolean;
  class?: string;
}

/// Copy button with its result kept next to the control instead of a toast.
export function CopyButton({
  text,
  title,
  ariaLabel,
  children,
  disabled = false,
  class: cls = "mini icon-btn",
}: Props) {
  const [notice, setNotice] = useState("");
  return (
    <>
      <button
        type="button"
        class={cls}
        disabled={disabled}
        title={title}
        aria-label={ariaLabel}
        onClick={() => {
          void copyText(text).then((ok) =>
            setNotice(ok ? "Copied" : "Clipboard unavailable"),
          );
        }}
      >
        {children}
      </button>
      {notice && (
        <span class="copy-note" role="status">
          {notice}
        </span>
      )}
    </>
  );
}
