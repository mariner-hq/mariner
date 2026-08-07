/* eslint-disable react-refresh/only-export-components -- usePopoverClose is a
   hook consumed by popover content; it lives with the component by design. */
import { createContext, useContext, useEffect, useMemo, useRef, type ReactNode } from "react";
import { usePopover } from "@/hooks/use-popover";
import { cn } from "@/lib/utils";

export interface PopoverProps {
  /** Rendered as a button that toggles the popover. */
  trigger: ReactNode;
  /** Popover content. */
  children: ReactNode;
  /** Accessible name for the trigger button and the dialog region. */
  label: string;
  align?: "left" | "right";
  className?: string;
  contentClassName?: string;
}

/** Lets content close the popover (e.g. a "view all" link navigating away). */
const PopoverCloseContext = createContext<{ close: () => void } | null>(null);

/** Non-menu popover for rich content (the activity bell): focus moves into
 *  the panel on open, Escape closes and returns focus to the trigger, Tab
 *  moves through the content naturally, and outside clicks close. Unlike
 *  DropdownMenu, the content is not restricted to menuitems. */
export function Popover({ trigger, children, label, align = "right", className, contentClassName }: PopoverProps) {
  const { open, toggle, close, rootRef, triggerRef } = usePopover();
  const panelRef = useRef<HTMLDivElement>(null);
  const contextValue = useMemo(() => ({ close }), [close]);

  useEffect(() => {
    if (!open) return;
    panelRef.current?.focus();
  }, [open]);

  return (
    <PopoverCloseContext.Provider value={contextValue}>
      <div ref={rootRef} className={cn("relative inline-block", className)}>
        <button
          ref={triggerRef}
          type="button"
          aria-label={label}
          aria-haspopup="dialog"
          aria-expanded={open}
          onClick={toggle}
        >
          {trigger}
        </button>
        {open && (
          <div
            ref={panelRef}
            role="dialog"
            aria-label={label}
            tabIndex={-1}
            className={cn(
              "absolute top-full z-40 mt-2 rounded-lg border border-outline-variant bg-surface-container-high shadow-2xl focus:outline-none",
              align === "right" ? "right-0" : "left-0",
              contentClassName,
            )}
          >
            {children}
          </div>
        )}
      </div>
    </PopoverCloseContext.Provider>
  );
}

/** Close the enclosing popover (used by content that navigates away). */
export function usePopoverClose() {
  return useContext(PopoverCloseContext);
}
