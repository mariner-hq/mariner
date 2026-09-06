import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";

import { ApiError, isApiError } from "@/lib/api";
import { partyKeys } from "@/lib/query-keys";
import { usePartyChatSend } from "@/features/party/hooks/use-party-actions";
import {
  PARTY_SEND_MAX_ATTEMPTS,
  PARTY_SEND_REACTION_INTERVAL_MS,
  PARTY_SEND_TEXT_INTERVAL_MS,
} from "@/features/party/lib/party-constants";
import type { PartyChatMessage } from "@/features/party/lib/party-types";

/**
 * Room-chat state for the player (MAR-049/chat): the message feed + the
 * send/reaction intents.
 *
 * The feed reads the `partyKeys.chat` cache — written by `usePartyRoom` on
 * every `party.chat` SSE event (append) and REPLACED on reconnect backfill
 * (the detail's `recent_chat` ring). Nothing here ever merges into the party
 * detail row, so message volume cannot churn the seat/transport chrome.
 *
 * Sends are control-POST intents with NO optimistic append: the server
 * stamps the message (id + seat display name) and every participant — the
 * sender included — receives the authoritative echo over the room SSE. On a
 * miss (SSE blip), the reconnect backfill covers it.
 *
 * ── The paced outbox ─────────────────────────────────────────────────────
 * The server enforces per-member anti-flood floors on ONE shared clock (text
 * 300 ms, reaction 1 s; 429 on overrun) and expects the client to pace bursts
 * itself. Every tap/Enter therefore ENQUEUES: the outbox drains serially,
 * spacing POSTs to those floors (anchored on our own 204 receipts, so the
 * floor is never undercut by latency) and absorbing a stray 429 (a second tab
 * of the same user shares the server clock) with a paced retry. Nothing a
 * member sends is dropped and nothing 429s into an error banner — a burst
 * merely drains at the server's pace. Only a terminal rejection (party
 * ended, seat gone, network down) surfaces as `sendError`.
 */

type SendKind = "text" | "reaction";

interface QueuedSend {
  kind: SendKind;
  body: string;
  attempts: number;
  resolve: () => void;
  reject: (reason: unknown) => void;
}

const isThrottled = (error: unknown) => isApiError(error) && error.code === "too_many_requests";

function gapFor(kind: SendKind): number {
  return kind === "reaction" ? PARTY_SEND_REACTION_INTERVAL_MS : PARTY_SEND_TEXT_INTERVAL_MS;
}

export function usePartyChat(partyId: string) {
  const queryClient = useQueryClient();
  const { data: messages = [] } = useQuery({
    queryKey: partyKeys.chat(partyId),
    // This observer NEVER fetches — `enabled: false` guarantees no queryFn
    // can clobber the cache. The cache is written exclusively by SSE appends
    // and the reconnect backfill (the detail's `recent_chat`); setQueryData
    // notifies observers of the key, which is all these consumers need.
    queryFn: async (): Promise<PartyChatMessage[]> =>
      queryClient.getQueryData(partyKeys.chat(partyId)) ?? [],
    enabled: false,
  });
  const send = usePartyChatSend();
  // The outbox runs across renders — the mutation's fns are stable, but go
  // through refs so a drained closure never captures a stale instance.
  const mutateRef = useRef(send.mutateAsync);
  const resetRef = useRef(send.reset);
  mutateRef.current = send.mutateAsync;
  resetRef.current = send.reset;

  const partyIdRef = useRef(partyId);
  partyIdRef.current = partyId;
  const queueRef = useRef<QueuedSend[]>([]);
  const lastSentRef = useRef<number | null>(null);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const drainingRef = useRef(false);
  const generationRef = useRef(0);
  const [outbox, setOutbox] = useState(0); // queue depth — >0 means busy

  const clearTimer = useCallback(() => {
    if (timerRef.current != null) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const drain = useCallback(async () => {
    if (drainingRef.current) return;
    drainingRef.current = true;
    const generation = generationRef.current;
    try {
      while (generationRef.current === generation) {
        const item = queueRef.current.at(0);
        if (item == null) break;
        const last = lastSentRef.current;
        const wait = last == null ? 0 : Math.max(0, last + gapFor(item.kind) - Date.now());
        if (wait > 0) {
          // Pacing gap — hold until the floor since the last accepted POST.
          await new Promise<void>((release) => {
            timerRef.current = setTimeout(release, wait);
          });
          timerRef.current = null;
          if (generationRef.current !== generation) break; // flushed mid-wait
          continue; // clock may have moved — recompute against the head
        }
        try {
          await mutateRef.current({
            partyId: partyIdRef.current,
            kind: item.kind,
            body: item.body,
          });
        } catch (error) {
          if (isThrottled(error) && item.attempts < PARTY_SEND_MAX_ATTEMPTS) {
            // The server's clock says "not yet" (a pacing miss — usually a
            // second tab sharing this member's floor). Absorb it: restart the
            // clock from now and retry after the gap.
            item.attempts += 1;
            lastSentRef.current = Date.now();
            resetRef.current();
            continue;
          }
          // Terminal rejection (party ended / seat gone / network / 422) —
          // surface it. The mutation error state carries the reason.
          queueRef.current.shift();
          setOutbox(queueRef.current.length);
          item.reject(error);
          continue; // let the next queued item try (it fails fast if the room died)
        }
        // Accepted (204): the server stamped its clock at receipt, which this
        // 204 receipt post-dates — the next gap is measured from here.
        lastSentRef.current = Date.now();
        queueRef.current.shift();
        setOutbox(queueRef.current.length);
        item.resolve();
        resetRef.current();
      }
    } finally {
      drainingRef.current = false;
      setOutbox(queueRef.current.length);
      // An enqueue that landed while the drain was winding down must not be
      // stranded — pick it up.
      if (queueRef.current.length > 0 && generationRef.current === generation) {
        void drain();
      }
    }
  }, []);

  /** Drop everything queued (room switched / unmounted) without sending. */
  const flush = useCallback(
    (reason: unknown) => {
      generationRef.current += 1;
      clearTimer();
      const pending = queueRef.current.splice(0);
      setOutbox(0);
      for (const item of pending) item.reject(reason);
    },
    [clearTimer],
  );

  // A same-instance party switch (the player re-keys hooks without remounting)
  // must not deliver the old room's queue into the new room.
  const partyKeyRef = useRef(partyId);
  useEffect(() => {
    if (partyKeyRef.current === partyId) return;
    partyKeyRef.current = partyId;
    lastSentRef.current = null;
    flush(new ApiError("cancelled", "Party room changed"));
  }, [partyId, flush]);

  // Clear a pending pacing hold on unmount.
  useEffect(() => clearTimer, [clearTimer]);

  const enqueue = useCallback(
    (kind: SendKind, body: string): Promise<void> => {
      const room = partyIdRef.current;
      if (room.length === 0) return Promise.resolve();
      return new Promise<void>((resolve, reject) => {
        queueRef.current.push({ kind, body, attempts: 0, resolve, reject });
        setOutbox(queueRef.current.length);
        void drain();
      });
    },
    [drain],
  );

  const sendText = useCallback(
    (body: string): Promise<void> => {
      const text = body.trim();
      if (text.length === 0) return Promise.resolve();
      return enqueue("text", text);
    },
    [enqueue],
  );
  const react = useCallback(
    (emoji: string): Promise<void> => {
      if (partyIdRef.current.length === 0) return Promise.resolve();
      return enqueue("reaction", emoji);
    },
    [enqueue],
  );

  return {
    messages,
    sendText,
    react,
    /** The outbox has queued or in-flight sends — the send affordances can
     *  show a busy state (they are never disabled: taps enqueue). */
    sending: outbox > 0,
    /** The last send terminally failed (server unreachable / rejected). */
    sendError: send.isError,
    /** Clear the surfaced error after the user retries or edits. */
    resetSendError: () => send.reset(),
  };
}
