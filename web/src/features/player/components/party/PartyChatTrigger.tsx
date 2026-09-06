import { useEffect, useRef } from "react";
import { MessageCircle } from "lucide-react";

import { usePartyChat } from "@/features/party/hooks/use-party-chat";
import { strings } from "@/lib/strings";

export interface PartyChatTriggerProps {
  partyId: string;
  /** The chat drawer is open — arrivals are being read, no badge. */
  open: boolean;
  onOpen: () => void;
}

/**
 * The top-bar chat trigger (player, party-live only). Self-subscribes to the
 * chat cache so the unread dot updates on messages even though the memoized
 * top bar does not re-render on chat volume. Messages that arrive while the
 * drawer is closed (and after it has been opened once) badge the button;
 * pre-first-open history is absorbed silently. Reactions never badge — they
 * fly over the picture (their own signal) and the toast layer skips them the
 * same way (gauntlet N7): the dot means "unread conversation".
 */
export function PartyChatTrigger({ partyId, open, onOpen }: PartyChatTriggerProps) {
  const { messages } = usePartyChat(partyId);
  const partyIdRef = useRef<string | null>(null);
  const latestId = messages.length > 0 ? messages[messages.length - 1].id : 0;
  const lastSeenRef = useRef<number | null>(null);

  useEffect(() => {
    if (partyIdRef.current !== partyId) {
      // New room (mount or a same-instance party switch): its history is not
      // "unread" — absorb it. The badge counts only what arrives after the
      // drawer has been opened once.
      partyIdRef.current = partyId;
      lastSeenRef.current = latestId;
    } else if (open) {
      // The drawer is up — arrivals are being read.
      lastSeenRef.current = latestId;
    }
  }, [partyId, open, latestId]);

  const unread =
    open || lastSeenRef.current === null
      ? 0
      : messages.filter((m) => m.kind === "text" && m.id > (lastSeenRef.current ?? 0)).length;

  return (
    <button
      type="button"
      aria-label={
        unread > 0 ? strings.party.chat.openChatUnread(unread) : strings.party.chat.openChat
      }
      onClick={onOpen}
      className="relative rounded-full p-unit text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
    >
      <MessageCircle className="h-5 w-5" aria-hidden="true" />
      {unread > 0 && (
        <span
          aria-hidden="true"
          className="absolute right-1 top-1 flex h-2 w-2 rounded-full bg-accent-sea-glass"
        />
      )}
    </button>
  );
}
