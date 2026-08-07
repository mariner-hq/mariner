import { useEffect, useId, useRef, type ReactNode } from "react";
import { X } from "lucide-react";
import { focusablesIn } from "@/lib/focus";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface DialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title?: string;
  description?: string;
  children?: ReactNode;
  className?: string;
}

/** Centered modal over a dim scrim — PIN, share, rematch, forms (§9/§6).
 *  Manages focus per design-system.md §13: focus moves in on open, Tab is
 *  trapped inside, and focus returns to the trigger on close. */
export function Dialog({ open, onOpenChange, title, description, children, className }: DialogProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  const titleId = useId();
  // Latest-callback ref: the document keydown listener and the focus restore
  // depend on the callback identity, so keep it fresh without re-running the
  // effect (and re-locking scroll) on every render.
  const onOpenChangeRef = useRef(onOpenChange);
  useEffect(() => {
    onOpenChangeRef.current = onOpenChange;
  });

  useEffect(() => {
    if (!open) return;
    const previouslyFocused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const panel = panelRef.current;

    // Move focus into the dialog (the panel itself — it's focusable via tabIndex).
    panel?.focus();

    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onOpenChangeRef.current(false);
        return;
      }
      if (event.key !== "Tab" || !panel) return;
      const focusables = focusablesIn(panel);
      if (focusables.length === 0) return;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement;
      // Tab from the panel itself or the last control wraps to the first;
      // Shift+Tab from the panel itself or the first control wraps to the last.
      if (event.shiftKey && (active === first || active === panel)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (active === last || active === panel)) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    document.body.style.overflow = "hidden";
    return () => {
      document.removeEventListener("keydown", onKey);
      document.body.style.overflow = "";
      previouslyFocused?.focus();
    };
  }, [open]);

  if (!open) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby={title ? titleId : undefined}
      className="fixed inset-0 z-50 flex items-center justify-center p-4"
    >
      {/* Scrim: click-to-close but never a tab stop — otherwise Shift+Tab from
          the panel would escape the trap onto the backdrop. */}
      <button
        type="button"
        aria-label={strings.common.closeDialog}
        tabIndex={-1}
        className="absolute inset-0 cursor-default bg-overlay-scrim"
        onClick={() => onOpenChangeRef.current(false)}
      />
      <div
        ref={panelRef}
        tabIndex={-1}
        className={cn(
          "relative w-full max-w-md rounded-xl border border-outline-variant bg-surface-container-high p-6 shadow-2xl focus:outline-none",
          className,
        )}
      >
        <div className="absolute left-0 top-0 h-1 w-full rounded-t-xl bg-gradient-to-r from-transparent via-accent-sea-glass/50 to-transparent" />
        <button
          type="button"
          aria-label={strings.common.closeDialog}
          onClick={() => onOpenChange(false)}
          className="absolute right-4 top-4 rounded-full p-1 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
        >
          <X className="h-4 w-4" />
        </button>
        {title && <h2 id={titleId} className="text-headline-md font-headline-md text-on-surface">{title}</h2>}
        {description && <p className="mt-1 text-body-md text-on-surface-variant">{description}</p>}
        <div className="mt-5">{children}</div>
      </div>
    </div>
  );
}
