import { memo, useRef } from "react";
import type { ReactNode } from "react";
import { X } from "lucide-react";

import { useModalFocus } from "@/hooks/use-modal-focus";
import { strings } from "@/lib/strings";

export interface PlayerDrawerProps {
  /** Closed drawers render nothing; the parent owns the open state. */
  open: boolean;
  onClose: () => void;
  /** Accessible dialog name — also the header title. */
  title: string;
  children: ReactNode;
}

/** Right-side drawer shell — frame, header and focus trap — shared by the
 *  settings, episodes and party chat. It occupies the strip the stage vacates. */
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
      className="pointer-events-auto fixed inset-y-0 end-0 z-40 flex w-[min(20rem,100vw)] flex-col border-s border-outline-variant bg-surface-container-high shadow-2xl focus:outline-none"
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
