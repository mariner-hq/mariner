import { useCallback, useEffect, useRef, useState } from "react";
import { MessageCircle } from "lucide-react";

import { usePartyChat } from "@/features/party/hooks/use-party-chat";
import {
  PARTY_MESSAGE_TOAST_MAX,
  PARTY_MESSAGE_TOAST_MS,
} from "@/features/party/lib/party-constants";
import { strings } from "@/lib/strings";

export interface PartyChatToastProps {
  partyId: string;
  /** The chat drawer is open — arrivals are being read, no toast. */
  open: boolean;
  onOpen: () => void;
}

interface ToastItem {
  id: number;
  name: string;
  body: string;
}

/**
 * Incoming TEXT previews while the chat drawer is closed: each arrival stacks a
 * pill with its own auto-dismiss timer, oldest dropped past the max, and
 * reactions never toast. Self-subscribes to the chat cache so it updates without
 * re-rendering the memoized shell; the `right-16` inset keeps it reading as a
 * player-surface chip rather than an OS toast at the screen edge.
 */
export function PartyChatToast({ partyId, open, onOpen }: PartyChatToastProps) {
  const { messages } = usePartyChat(partyId);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  // Newest TEXT id handled — reactions are skipped (their own overlay) and old
  // history must never re-toast.
  const lastTextIdRef = useRef(-1);
  const timersRef = useRef(new Map<number, ReturnType<typeof setTimeout>>());

  const partyIdRef = useRef<string | null>(null);
  const latestText = (() => {
    for (let i = messages.length - 1; i >= 0; i--) {
      if (messages[i].kind === "text") return messages[i];
    }
    return null;
  })();

  const clearTimers = useCallback(() => {
    for (const timer of timersRef.current.values()) clearTimeout(timer);
    timersRef.current.clear();
  }, []);

  // On mount and on a same-instance party switch the room's current history is
  // absorbed silently, so a switch never replays the new room's backlog.
  useEffect(() => {
    if (partyIdRef.current !== partyId) {
      partyIdRef.current = partyId;
      lastTextIdRef.current = latestText?.id ?? -1;
      setToasts([]);
      clearTimers();
      return;
    }
    if (open) {
      setToasts([]);
      clearTimers();
      return;
    }
    if (latestText == null || latestText.id <= lastTextIdRef.current) return;
    lastTextIdRef.current = latestText.id;
    const pill: ToastItem = {
      id: latestText.id,
      name: latestText.display_name,
      body: latestText.body,
    };
    setToasts((current) => [...current, pill].slice(-PARTY_MESSAGE_TOAST_MAX));
    // Each pill auto-dismisses on its own timer (guarded to its own id, so a
    // later pill never kills an earlier one).
    const timer = setTimeout(() => {
      timersRef.current.delete(pill.id);
      setToasts((current) => current.filter((toast) => toast.id !== pill.id));
    }, PARTY_MESSAGE_TOAST_MS);
    timersRef.current.set(pill.id, timer);
  }, [partyId, latestText, open, clearTimers]);

  useEffect(() => {
    const timers = timersRef.current;
    return () => {
      for (const timer of timers.values()) clearTimeout(timer);
    };
  }, []);

  if (toasts.length === 0) return null;

  return (
    <div className="pointer-events-none absolute bottom-44 right-16 z-20 flex flex-col items-end gap-2">
      {toasts.map((toast) => (
        <button
          key={toast.id}
          type="button"
          onClick={() => {
            const timer = timersRef.current.get(toast.id);
            if (timer != null) clearTimeout(timer);
            timersRef.current.delete(toast.id);
            setToasts((current) => current.filter((t) => t.id !== toast.id));
            onOpen();
          }}
          aria-label={strings.party.chat.preview(toast.name, toast.body)}
          className="pointer-events-auto flex max-w-xs items-center gap-2 rounded-full bg-surface-container-high/70 py-2 pl-3 pr-4 text-base font-medium text-on-surface shadow-lg backdrop-blur transition-colors hover:bg-surface-container-high hover:text-accent-sea-glass"
        >
          <MessageCircle className="h-5 w-5 shrink-0 text-accent-sea-glass" aria-hidden="true" />
          <span dir="auto" className="truncate">
            {strings.party.chat.preview(toast.name, toast.body)}
          </span>
        </button>
      ))}
    </div>
  );
}
