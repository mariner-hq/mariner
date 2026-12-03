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
 * Top-bar chat trigger. Self-subscribes to the chat cache so the unread dot
 * updates even though the memoized top bar doesn't re-render on chat volume.
 * Only messages after the drawer first opens badge; reactions never do.
 */
export function PartyChatTrigger({ partyId, open, onOpen }: PartyChatTriggerProps) {
  const { messages } = usePartyChat(partyId);
  const partyIdRef = useRef<string | null>(null);
  const latestId = messages.length > 0 ? messages[messages.length - 1].id : 0;
  const lastSeenRef = useRef<number | null>(null);

  useEffect(() => {
    if (partyIdRef.current !== partyId) {
      // New room (mount or a same-instance party switch): its history is not
      // "unread" — the badge counts only what arrives after the first open.
      partyIdRef.current = partyId;
      lastSeenRef.current = latestId;
    } else if (open) {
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
      className="relative rounded-full p-unit text-on-media transition-colors hover:bg-on-media/10 hover:text-on-media-accent"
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
