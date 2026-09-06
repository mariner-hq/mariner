import { memo, useRef } from "react";
import type { ReactNode } from "react";
import { X } from "lucide-react";

import { useModalFocus } from "@/hooks/use-modal-focus";
import { strings } from "@/lib/strings";

export interface PlayerDrawerProps {
  /** Closed drawers render nothing; kept mounted callers must pass their own
   *  open/close state (same contract the settings panel used). */
  open: boolean;
  onClose: () => void;
  /** Accessible dialog name — also the header title. */
  title: string;
  children: ReactNode;
}

/**
 * The player's right-side drawer shell — the frame + header + focus trap the
 * settings panel and the party chat panel share (ADR-033: one concern per
 * module; two concrete consumers earned the extraction). Rendered by
 * `PlayerShell`, `fixed inset-y-0 right-0 z-40 w-80` — it sits in the strip
 * the stage vacates when a drawer is open (the provider shrinks the stage's
 * right edge by the same width).
 */
export const PlayerDrawer = memo(function PlayerDrawer({
  open,
  onClose,
  title,
  children,
}: PlayerDrawerProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  useModalFocus(open, panelRef, onClose);

  if (!open) return null;

  return (
    <div
      ref={panelRef}
      role="dialog"
      aria-label={title}
      tabIndex={-1}
      className="pointer-events-auto fixed inset-y-0 right-0 z-40 flex w-80 max-w-full flex-col border-l border-outline-variant bg-surface-container-high shadow-2xl focus:outline-none"
    >
      <div className="flex items-center justify-between border-b border-outline-variant/40 px-4 py-3">
        <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>
        <button
          type="button"
          aria-label={strings.player.close}
          onClick={onClose}
          className="rounded-full p-1.5 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
        >
          <X className="h-5 w-5" />
        </button>
      </div>
      {children}
    </div>
  );
});
