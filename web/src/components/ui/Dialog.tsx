import { useEffect, useId, useRef, type ReactNode } from "react";
import { X } from "lucide-react";
import { useModalFocus } from "@/hooks/use-modal-focus";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface DialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Required: a role="dialog" needs an accessible name. */
  title: string;
  description?: string;
  children?: ReactNode;
  className?: string;
}

/** Centered modal over a dim scrim. Focus moves in on open, Tab is trapped, and
 *  focus returns to the trigger on close. */
export function Dialog({ open, onOpenChange, title, description, children, className }: DialogProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  const titleId = useId();
  // Latest-callback ref so the keydown listener and focus restore don't re-run
  // the effect (and re-lock scroll) on every render.
  const onOpenChangeRef = useRef(onOpenChange);
  useEffect(() => {
    onOpenChangeRef.current = onOpenChange;
  });

  // Focus move-in, trap, Escape and restore (shared with the player side panels).
  useModalFocus(open, panelRef, () => onOpenChangeRef.current(false));

  if (!open) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby={title ? titleId : undefined}
      className="pointer-events-auto fixed inset-0 z-50 flex items-center justify-center p-4"
    >
      {/* Scrim click closes, but it is never a tab stop or Shift+Tab would escape the trap. */}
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
        <h2 id={titleId} className="text-headline-md font-headline-md text-on-surface">{title}</h2>
        {description && <p className="mt-1 text-body-md text-on-surface-variant">{description}</p>}
        <div className="mt-5">{children}</div>
      </div>
    </div>
  );
}
