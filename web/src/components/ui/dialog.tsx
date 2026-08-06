import { useEffect, useRef, type ReactNode } from "react";
import { X } from "lucide-react";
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

const FOCUSABLE =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** Centered modal over a dim scrim — PIN, share, rematch, forms (§9/§6).
 *  Manages focus per design-system.md §13: focus moves in on open, Tab is
 *  trapped inside, and focus returns to the trigger on close. */
export function Dialog({ open, onOpenChange, title, description, children, className }: DialogProps) {
  const panelRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const previouslyFocused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const panel = panelRef.current;

    // Move focus into the dialog (the panel itself — it's focusable via tabIndex).
    panel?.focus();

    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onOpenChange(false);
        return;
      }
      if (event.key !== "Tab" || !panel) return;
      const focusables = panel.querySelectorAll<HTMLElement>(FOCUSABLE);
      if (focusables.length === 0) return;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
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
  }, [open, onOpenChange]);

  if (!open) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={title}
      className="fixed inset-0 z-50 flex items-center justify-center p-4"
    >
      <button
        type="button"
        aria-label={strings.common.closeDialog}
        className="absolute inset-0 cursor-default bg-overlay-scrim"
        onClick={() => onOpenChange(false)}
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
        {title && <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>}
        {description && <p className="mt-1 text-body-md text-on-surface-variant">{description}</p>}
        <div className="mt-5">{children}</div>
      </div>
    </div>
  );
}
