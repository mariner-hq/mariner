import {
  createContext,
  useContext,
  useEffect,
  useId,
  useMemo,
  useRef,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";
import { usePopover } from "@/lib/use-popover";
import { nextFocusableAfter } from "@/lib/focus";
import { cn } from "@/lib/utils";

export interface DropdownMenuProps {
  trigger: ReactNode;
  children: ReactNode;
  label: string;
  align?: "left" | "right";
  side?: "top" | "bottom";
  className?: string;
  disabled?: boolean;
}

/** Lets items close the menu on select without prop-drilling. */
const DropdownMenuContext = createContext<{ close: () => void } | null>(null);

const MENU_ITEM_SELECTOR = "[role='menuitem']:not(:disabled), [role='menuitemcheckbox']:not(:disabled)";

/** WAI-ARIA menu-button pattern: focus moves into the menu on open,
 *  Arrow/Home/End navigate, Escape returns focus to the trigger, Tab moves on. */
export function DropdownMenu({ trigger, children, label, align = "right", side = "bottom", className, disabled = false }: DropdownMenuProps) {
  const { open, setOpen, toggle, close, rootRef, triggerRef } = usePopover();
  const menuRef = useRef<HTMLDivElement>(null);
  const triggerId = useId();

  // Stable context value so items don't re-render when the menu's parent re-renders.
  const contextValue = useMemo(() => ({ close }), [close]);

  // Snapshot the tab stop after the trigger once per open — rescanning per Tab is wasteful.
  const nextFocusableRef = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (!open) return;
    nextFocusableRef.current = nextFocusableAfter(rootRef.current);
    // Focus the first item on open so keyboard navigation starts inside the menu.
    menuRef.current?.querySelector<HTMLElement>(MENU_ITEM_SELECTOR)?.focus();
  }, [open, rootRef]);

  function onMenuKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    const items = Array.from(menuRef.current?.querySelectorAll<HTMLElement>(MENU_ITEM_SELECTOR) ?? []);
    if (items.length === 0) return;
    const active = document.activeElement;
    const index = active instanceof HTMLElement ? items.indexOf(active) : -1;
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        items[(index + 1) % items.length].focus();
        break;
      case "ArrowUp":
        event.preventDefault();
        items[(index - 1 + items.length) % items.length].focus();
        break;
      case "Home":
        event.preventDefault();
        items[0].focus();
        break;
      case "End":
        event.preventDefault();
        items[items.length - 1].focus();
        break;
      case "Tab": {
        // preventDefault: otherwise the browser tabs from the removed item to the first element.
        event.preventDefault();
        const next = nextFocusableRef.current;
        setOpen(false);
        (next ?? triggerRef.current)?.focus();
        break;
      }
    }
  }

  return (
    <DropdownMenuContext.Provider value={contextValue}>
      <div ref={rootRef} className={cn("relative inline-block", className)}>
        <button
          ref={triggerRef}
          type="button"
          id={triggerId}
          aria-label={label}
          aria-haspopup="menu"
          aria-expanded={open}
          disabled={disabled}
          onClick={toggle}
          className="disabled:cursor-not-allowed"
        >
          {trigger}
        </button>
        {open && (
          <div
            ref={menuRef}
            role="menu"
            tabIndex={-1}
            aria-labelledby={triggerId}
            onKeyDown={onMenuKeyDown}
            className={cn(
              "absolute z-40 max-h-[min(32rem,72dvh)] w-max min-w-56 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-2xl border chrome-border bg-surface-container-high p-2 shadow-2xl",
              side === "top" ? "bottom-full mb-2" : "top-full mt-2",
              align === "right" ? "end-0" : "start-0",
            )}
          >
            {children}
          </div>
        )}
      </div>
    </DropdownMenuContext.Provider>
  );
}

export function DropdownMenuItem({
  children,
  onSelect,
  closeOnSelect = true,
  destructive = false,
  checked,
  disabled = false,
}: {
  children: ReactNode;
  onSelect?: () => void;
  closeOnSelect?: boolean;
  destructive?: boolean;
  /** Renders a `menuitemcheckbox` with `aria-checked` (stateful toggles). */
  checked?: boolean;
  disabled?: boolean;
}) {
  const menu = useContext(DropdownMenuContext);
  return (
    <button
      type="button"
      role={checked === undefined ? "menuitem" : "menuitemcheckbox"}
      aria-checked={checked}
      aria-disabled={disabled || undefined}
      // Focus is moved programmatically (arrows / open); one tab stop per menu.
      tabIndex={-1}
      disabled={disabled}
      onClick={() => {
        if (disabled) return;
        onSelect?.();
        // Selection closes the menu and returns focus to the trigger.
        if (closeOnSelect) menu?.close();
      }}
      className={cn(
        "flex min-h-11 w-full items-center gap-3 rounded-xl px-3.5 py-2 text-start text-sm font-medium transition-colors [&>svg]:size-4.5 [&>svg]:shrink-0",
        disabled && "cursor-not-allowed opacity-50",
        destructive
          ? "text-error hover:bg-error-container/40"
          : "text-on-surface hover:bg-surface-container-highest focus-visible:bg-surface-container-highest",
      )}
    >
      {children}
    </button>
  );
}
