import type { ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";

export interface ContextMenuItem {
  label: string;
  onSelect?: () => void;
  danger?: boolean;
  disabled?: boolean;
  separator?: boolean;
  title?: string;
}

interface Props {
  x: number;
  y: number;
  label: string;
  /// A non-interactive caption for menus that act on one specific object.
  heading?: string;
  items?: ContextMenuItem[];
  children?: ComponentChildren;
  className?: string;
  focusKey?: string | number;
  maxHeight?: string;
  zIndex?: number;
  onClose: () => void;
}

/// One fixed-position row menu for every right-click surface. Keeps focus on
/// the first enabled item, walks with arrows and closes on Esc, outside click
/// or scroll.
export function ContextMenu({
  x,
  y,
  label,
  heading,
  items = [],
  children,
  className = "",
  focusKey,
  maxHeight,
  zIndex,
  onClose,
}: Props) {
  const menuRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const [at, setAt] = useState({ x, y });

  useLayoutEffect(() => {
    const element = menuRef.current;
    if (!element) return;
    const rect = element.getBoundingClientRect();
    setAt({
      x: Math.max(8, Math.min(x, window.innerWidth - rect.width - 8)),
      y:
        y + rect.height <= window.innerHeight - 8
          ? Math.max(8, y)
          : Math.max(8, y - rect.height),
    });
  }, [x, y]);

  useEffect(() => {
    const close = () => closeRef.current();
    const enabled = () =>
      [...(menuRef.current?.querySelectorAll<HTMLButtonElement>(
        "button:not(:disabled)",
      ) ?? [])];
    enabled()[0]?.focus();
    const outside = (event: MouseEvent) => {
      const element = menuRef.current;
      if (!element) return;
      if (element.contains(event.target as Node)) return;
      // Scrollbar presses can target a shadow node rather than the menu div.
      const rect = element.getBoundingClientRect();
      if (
        event.clientX >= rect.left &&
        event.clientX <= rect.right &&
        event.clientY >= rect.top &&
        event.clientY <= rect.bottom
      ) {
        return;
      }
      close();
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopImmediatePropagation();
        close();
        return;
      }
      if (event.key === "Tab") {
        close();
        return;
      }
      const list = enabled();
      if (list.length === 0) return;
      if (
        event.key !== "ArrowDown" &&
        event.key !== "ArrowUp" &&
        event.key !== "Home" &&
        event.key !== "End"
      ) {
        return;
      }
      event.preventDefault();
      const active = list.indexOf(document.activeElement as HTMLButtonElement);
      const index =
        event.key === "Home"
          ? 0
          : event.key === "End"
            ? list.length - 1
            : active < 0
              ? event.key === "ArrowUp"
                ? list.length - 1
                : 0
              : event.key === "ArrowDown"
                ? (active + 1) % list.length
                : (active - 1 + list.length) % list.length;
      list[index]?.focus();
    };
    const scroll = (event: Event) => {
      if (menuRef.current?.contains(event.target as Node)) return;
      close();
    };
    document.addEventListener("mousedown", outside);
    document.addEventListener("keydown", key);
    window.addEventListener("scroll", scroll, true);
    return () => {
      document.removeEventListener("mousedown", outside);
      document.removeEventListener("keydown", key);
      window.removeEventListener("scroll", scroll, true);
    };
  }, [focusKey]);

  return (
    <div
      ref={menuRef}
      class={`row-menu ${className}`.trim()}
      role="menu"
      aria-label={label}
      style={{
        top: `${at.y}px`,
        left: `${at.x}px`,
        maxHeight,
        overflowY: maxHeight ? "auto" : undefined,
        zIndex,
      }}
      onPointerDown={(event) => event.stopPropagation()}
      onContextMenu={(event) => event.preventDefault()}
    >
      {heading && (
        <div class="row-menu-heading" role="presentation">
          {heading}
        </div>
      )}
      {children ??
        items.map((item) =>
          item.separator ? (
            <div key={item.label} class="page-menu-sep" role="separator" />
          ) : (
            <button
              key={item.label}
              type="button"
              role="menuitem"
              class={item.danger ? "danger" : undefined}
              disabled={item.disabled}
              title={item.title}
              onClick={() => {
                item.onSelect?.();
                onClose();
              }}
            >
              {item.label}
            </button>
          ),
        )}
    </div>
  );
}
