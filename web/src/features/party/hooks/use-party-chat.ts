import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";

import { ApiError, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { partyKeys } from "@/lib/query-keys";
import { usePartyChatSend } from "@/features/party/hooks/use-party-actions";
import {
  PARTY_SEND_MAX_ATTEMPTS,
  PARTY_SEND_REACTION_INTERVAL_MS,
  PARTY_SEND_TEXT_INTERVAL_MS,
} from "@/features/party/lib/party-constants";
import type { PartyChatMessage } from "@/features/party/lib/party-types";

/**
 * Room-chat state for the player: the feed plus send/reaction intents. Sends
 * are control POSTs with no optimistic append, and the outbox spaces them to
 * the server's anti-flood floors so a burst is paced instead of rejected.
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
    // This observer never fetches; the cache is written only by SSE appends and
    // the reconnect backfill.
    queryFn: async (): Promise<PartyChatMessage[]> =>
      queryClient.getQueryData(partyKeys.chat(partyId)) ?? [],
    enabled: false,
  });
  const send = usePartyChatSend();
  // The outbox outlives renders, so go through refs to avoid stale closures.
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
            // A second tab sharing this member's floor can trip a 429;
            // restart the clock and retry after the gap.
            item.attempts += 1;
            lastSentRef.current = Date.now();
            resetRef.current();
            continue;
          }
          // Terminal rejection (party ended, seat gone, network, 422) — surface it.
          queueRef.current.shift();
          setOutbox(queueRef.current.length);
          item.reject(error);
          continue; // let the next queued item try (it fails fast if the room died)
        }
        // The 204 receipt post-dates the server's stamp, so the next gap starts here.
        lastSentRef.current = Date.now();
        queueRef.current.shift();
        setOutbox(queueRef.current.length);
        item.resolve();
        resetRef.current();
      }
    } finally {
      drainingRef.current = false;
      setOutbox(queueRef.current.length);
      // An enqueue that lands while the drain winds down must not be stranded.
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

  // A same-instance party switch must not deliver the old room's queue.
  const partyKeyRef = useRef(partyId);
  useEffect(() => {
    if (partyKeyRef.current === partyId) return;
    partyKeyRef.current = partyId;
    lastSentRef.current = null;
    flush(new ApiError("cancelled", strings.apiErrors.cancelled));
  }, [partyId, flush]);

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
    resetSendError: () => send.reset(),
  };
}
