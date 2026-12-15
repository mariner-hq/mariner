import { memo, useCallback, useEffect, useRef, useState } from "react";
import { ArrowUp, Loader2, MessageSquareHeart } from "lucide-react";

import { Avatar } from "@/components/ui/Avatar";
import { PlayerDrawer } from "@/features/player/components/PlayerDrawer";
import { avatarUrl } from "@/features/profile/lib/avatar-art";
import { usePartyChat } from "@/features/party/hooks/use-party-chat";
import {
  PARTY_CHAT_MAX_LEN,
  PARTY_REACTION_EMOJIS,
} from "@/features/party/lib/party-constants";
import type { PartyChatMessage } from "@/features/party/lib/party-types";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

export interface PartyChatPanelProps {
  partyId: string;
  myUserId: string;
  open: boolean;
  onClose: () => void;
}

/**
 * Two affordances over one room channel: text lines and the reaction strip, whose taps also
 * land a chat line — the fly animation is garnish, the chat feed is the record.
 * Bodies are `dir="auto"`; row alignment stays sender-based, only text direction is per message.
 */
export const PartyChatPanel = memo(function PartyChatPanel({
  partyId,
  myUserId,
  open,
  onClose,
}: PartyChatPanelProps) {
  const { messages, sendText, react, sending, sendError, resetSendError } = usePartyChat(partyId);
  const [draft, setDraft] = useState("");
  const feedRef = useRef<HTMLDivElement>(null);
  const pinnedToBottomRef = useRef(true);

  // Auto-scroll to the newest message unless the reader scrolled up.
  useEffect(() => {
    const feed = feedRef.current;
    if (feed && pinnedToBottomRef.current) {
      feed.scrollTop = feed.scrollHeight;
    }
  }, [messages]);

  const handleScroll = useCallback(() => {
    const feed = feedRef.current;
    if (!feed) return;
    pinnedToBottomRef.current = feed.scrollHeight - feed.scrollTop - feed.clientHeight < 24;
  }, []);

  const submit = useCallback(async () => {
    const body = draft.trim();
    if (!body) return;
    setDraft("");
    resetSendError();
    try {
      // Enqueues into the paced outbox — resolves once the server accepted it.
      await sendText(body);
    } catch {
      // A queued send terminally failed (party ended / unreachable). Restore the message ONLY
      // if the box is still empty — never clobber something typed while the outbox drained.
      setDraft((current) => (current.trim().length === 0 ? body : current));
    }
  }, [draft, resetSendError, sendText]);

  const fireReaction = useCallback(
    (emoji: string) => {
      resetSendError();
      // Fire-and-forget into the paced outbox: a burst enqueues and drains at the server's
      // reaction pace; a terminal rejection surfaces through `sendError`.
      void react(emoji).catch(() => {});
    },
    [react, resetSendError],
  );

  return (
    <PlayerDrawer open={open} onClose={onClose} title={strings.party.chat.title}>
      <div ref={feedRef} onScroll={handleScroll} className="flex-1 space-y-3 overflow-y-auto p-4" role="log" aria-live="polite" aria-relevant="additions">
        {messages.length === 0 ? (
          <p className="px-1 text-sm text-on-surface-variant">{strings.party.chat.emptyRoom}</p>
        ) : (
          messages.map((message) => (
            <ChatLine key={message.id} message={message} mine={message.user_id === myUserId} />
          ))
        )}
      </div>

      <div className="border-t border-outline-variant/40 p-3">
        <div className="mb-2 flex items-center justify-between gap-1">
          <div className="flex items-center gap-0.5" role="toolbar" aria-label={strings.party.chat.title}>
            {PARTY_REACTION_EMOJIS.map((emoji) => (
              <button
                key={emoji}
                type="button"
                onClick={() => fireReaction(emoji)}
                className="rounded-lg p-1 text-xl transition-transform motion-allowed:hover:scale-125"
                aria-label={strings.party.chat.reactWith(emoji)}
              >
                {emoji}
              </button>
            ))}
          </div>
          <MessageSquareHeart className="h-4 w-4 shrink-0 text-on-surface-variant" aria-hidden="true" />
        </div>

        {sendError && (
          <p role="alert" className="mb-2 text-xs text-error">
            {strings.party.chat.sendFailed}
          </p>
        )}

        <form
          className="flex items-center gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          {/* Mirrors the server cap (`PARTY_CHAT_MAX_LEN`) so an over-long message fails fast instead of a generic 422. */}
          <input
            type="text"
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            placeholder={strings.party.chat.placeholder}
            dir="auto"
            enterKeyHint="send"
            maxLength={PARTY_CHAT_MAX_LEN}
            aria-label={strings.party.chat.placeholder}
            className="min-w-0 flex-1 rounded-full border border-outline-variant/50 bg-surface-container px-3.5 py-2 text-sm text-on-surface placeholder:text-on-surface-variant focus:border-accent-sea-glass focus:outline-none"
          />
          <button
            type="submit"
            disabled={draft.trim().length === 0}
            aria-label={strings.party.chat.send}
            className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-accent-sea-glass text-on-primary transition-colors hover:bg-accent-sea-glass/90 disabled:cursor-not-allowed disabled:opacity-50"
          >
            {sending ? (
              <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
            ) : (
              <ArrowUp className="h-4 w-4" aria-hidden="true" />
            )}
          </button>
        </form>
      </div>
    </PlayerDrawer>
  );
});

/** One chat line: a text message, or the "X reacted ❤️" form of a reaction. */
function ChatLine({ message, mine }: { message: PartyChatMessage; mine: boolean }) {
  const isReaction = message.kind === "reaction";
  const label = mine ? strings.party.you : message.display_name;
  return (
    <div className={cn("flex items-start gap-2", mine && "flex-row-reverse")}>
      <Avatar name={message.display_name} src={avatarUrl(message.avatar_key)} size="sm" />
      <div className={cn("flex min-w-0 flex-col", mine ? "items-end" : "items-start")}>
        {isReaction ? (
          <p className="max-w-full break-words text-sm text-on-surface-variant">
            <span dir="auto" className="font-medium text-on-surface">
              {strings.party.chat.reactedLine(label, message.body)}
            </span>
          </p>
        ) : (
          <>
            <span className="text-xs text-on-surface-variant">{label}</span>
            <p
              dir="auto"
              className="max-w-full whitespace-pre-wrap break-words rounded-2xl border border-outline-variant/30 bg-surface-container-high px-3 py-1.5 text-sm text-on-surface"
            >
              {message.body}
            </p>
          </>
        )}
      </div>
    </div>
  );
}
