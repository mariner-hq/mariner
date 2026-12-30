import { useCallback, useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";

import { isApiError } from "@/lib/api";
import { useCurrentUser } from "@/hooks/use-auth";
import { partyKeys } from "@/lib/query-keys";
import { closePartyStream, onPartyError, onPartyOpen, usePartyStream } from "@/features/party/lib/party-stream";
import type { PartyRoomEvent } from "@/features/party/lib/party-types";
import type {
  PartyChatMessage,
  PartyDetail,
  PartyEndReason,
} from "@/features/party/lib/party-types";
import { applyPartyEvent, bindPartyRecovery, fetchPartyDetail, retirePartySnapshots, usePartyDetail } from "@/features/party/hooks/use-party-detail";
import { PARTY_CHAT_CACHE_MAX } from "@/features/party/lib/party-constants";

/** Subscribes to the party room's SSE, merges events into the cached detail
 *  row, and reports eviction when a reconnect proves the seat is gone. */

export type PartyRoomStatus = "connecting" | "connected" | "evicted" | "ended";

// A paused room sends no heartbeats. Retry only failed snapshot reads, never
// playback commands or successful connections on a polling interval.
const RECOVERY_DELAYS_MS = [1000, 2000, 4000, 8000] as const;

export type PartyDetailRefresh =
  | { kind: "fresh"; detail: PartyDetail }
  | { kind: "gone" }
  | { kind: "transient" };

/** Only 404/403 mean the room or item is gone for good; everything else
 *  (network, 5xx) is transient and must not evict a seated member. */
export function classifyPartyDetailError(error: unknown): "gone" | "transient" {
  if (isApiError(error) && (error.code === "not_found" || error.code === "forbidden")) {
    return "gone";
  }
  return "transient";
}

export interface UsePartyRoomResult {
  /** "evicted" and "ended" are terminal — the stream is stopped. */
  status: PartyRoomStatus;
  endedReason: PartyEndReason | null;
  retrySync: (() => void) | null;
}

/** Appends to the chat cache, bounded by the server ring's depth; reconnect
 *  backfill replaces the cache rather than appending. */
export function appendPartyChat(
  current: PartyChatMessage[] | undefined,
  message: PartyChatMessage,
): PartyChatMessage[] {
  // The server ring and ordered stream share a monotonic message counter.
  if (current?.length && message.id <= current[current.length - 1].id) return current;
  const next = current ? [...current, message] : [message];
  return next.length > PARTY_CHAT_CACHE_MAX ? next.slice(-PARTY_CHAT_CACHE_MAX) : next;
}

export function usePartyRoom(
  partyId: string,
  onEvent?: (event: PartyRoomEvent) => void,
  options?: { watching?: boolean },
): UsePartyRoomResult {
  const queryClient = useQueryClient();
  const { data: me } = useCurrentUser();
  const { data: detail } = usePartyDetail(partyId);
  const [status, setStatus] = useState<PartyRoomStatus>("connecting");
  const [endedReason, setEndedReason] = useState<PartyEndReason | null>(null);
  const [retrySync, setRetrySync] = useState<(() => void) | null>(null);

  const myUserId = me?.id ?? "";
  // A detail fetch succeeds for any viewer, so only a seat makes the
  // membership-gated SSE valid.
  const isMember =
    detail != null && myUserId.length > 0 && detail.seats.some((seat) => seat.user_id === myUserId);

  // An eviction stays terminal only while the caller's seat is gone; a join
  // mints a new seat under the same party id and must re-open the stream.
  const effectiveStatus: PartyRoomStatus = status === "evicted" && isMember ? "connecting" : status;

  const onEventRef = useRef(onEvent);
  useEffect(() => {
    onEventRef.current = onEvent;
  }, [onEvent]);

  // Set on party.ended: the server drops the stream right after, and the
  // resulting error must not flip the terminal state to evicted.
  const endedRef = useRef(false);
  // A replacement may open before the failed handshake's detail GET
  // finishes. Only the latest connection may update membership or chat.
  const recovery = useRef<AbortController | null>(null);
  const retryTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const invalidateRefresh = useCallback(() => {
    setRetrySync(null);
    recovery.current?.abort();
    recovery.current = null;
    clearTimeout(retryTimer.current);
    retryTimer.current = undefined;
  }, []);

  // Superseded reads return no result. They must never start another retry.
  const refreshDetail = useCallback(async (signal: AbortSignal): Promise<PartyDetailRefresh | undefined> => {
    try {
      const fresh = await fetchPartyDetail(queryClient, partyId, signal);
      if (!fresh || signal.aborted) return;
      return { kind: "fresh", detail: fresh };
    } catch (error) {
      if (signal.aborted) return;
      return classifyPartyDetailError(error) === "gone" ? { kind: "gone" } : { kind: "transient" };
    }
  }, [partyId, queryClient]);

  useEffect(() => {
    setStatus("connecting");
    setEndedReason(null);
    endedRef.current = false;
  }, [partyId]);

  // Subscribing arms the seat server-side. The live-room hub passes
  // `watching: false` so merely viewing the lobby does not count as watching.
  const watching = options?.watching ?? true;

  // Terminal statuses stop delivery; a dead room must not keep retrying.
  const terminal = effectiveStatus === "evicted" || effectiveStatus === "ended";
  const subscribed =
    partyId.length > 0 && isMember && !terminal && (watching || detail.state !== "live");
  usePartyStream(subscribed ? partyId : "", (event) => {
    switch (event.event) {
      case "party.updated":
      case "party.transport":
      case "party.live": {
        applyPartyEvent(queryClient, partyId, event, myUserId);
        // A live event that drops the caller's seat is terminal even while
        // the connection is open, so the UI flips at once.
        if (event.event === "party.updated" && !event.seats.some((seat) => seat.user_id === myUserId)) {
          retirePartySnapshots(queryClient, partyId);
          invalidateRefresh();
          setStatus("evicted");
          closePartyStream(partyId);
        }
        break;
      }
      case "party.ended": {
        retirePartySnapshots(queryClient, partyId);
        invalidateRefresh();
        endedRef.current = true;
        setEndedReason(event.reason);
        setStatus("ended");
        break;
      }
      case "party.chat": {
        // Chat stays on its own cache so message volume cannot churn the
        // seat/transport render path.
        queryClient.setQueryData(partyKeys.chat(partyId), (prev?: PartyChatMessage[]) =>
          appendPartyChat(prev, event.message),
        );
        break;
      }
    }
    onEventRef.current?.(event);
  });

  // Reconnect recovery and eviction detection ride the connection itself,
  // except on pages that deliberately do not arm the seat.
  useEffect(() => {
    if (!subscribed) return;
    const attempt = (signal: AbortSignal, retries: number) => {
      if (endedRef.current || signal.aborted) return;
      void refreshDetail(signal).then((result) => {
        if (!result || signal.aborted) return;
        if (result.kind === "transient") {
          const delay = RECOVERY_DELAYS_MS.at(retries);
          if (delay !== undefined) {
            retryTimer.current = setTimeout(() => attempt(signal, retries + 1), delay);
          } else {
            setRetrySync(() => () => {
              if (!signal.aborted) reconcile();
            });
          }
          return;
        }
        if (result.kind === "gone") {
          retirePartySnapshots(queryClient, partyId);
          // A gone room while the caller holds a seat means the room ended,
          // not that the seat was evicted; read it as ended so the tail plays.
          endedRef.current = true;
          setEndedReason("item_completed");
          setStatus("ended");
          closePartyStream(partyId);
          return;
        }
        // Commit the snapshot and its membership verdict together. Losing a
        // seat can itself tear down this effect and abort the recovery.
        queryClient.setQueryData(partyKeys.detail(partyId), result.detail);
        if (!result.detail.seats.some((seat) => seat.user_id === myUserId)) {
          retirePartySnapshots(queryClient, partyId);
          setStatus("evicted");
          closePartyStream(partyId);
        }
      });
    };
    const reconcile = () => {
      if (endedRef.current) return;
      invalidateRefresh();
      recovery.current = new AbortController();
      attempt(recovery.current.signal, 0);
    };
    const offOpen = onPartyOpen(partyId, () => {
      if (endedRef.current) return;
      setStatus("connected");
      // The connect-arm broadcast precedes this subscriber. Both open and
      // error must decide membership from the reconciled snapshot.
      reconcile();
    });
    const offError = onPartyError(partyId, reconcile);
    const unbind = bindPartyRecovery(queryClient, partyId, reconcile);
    return () => {
      unbind?.();
      invalidateRefresh();
      offOpen();
      offError();
    };
  }, [partyId, subscribed, refreshDetail, invalidateRefresh, myUserId, queryClient]);

  return { status: effectiveStatus, endedReason, retrySync: subscribed ? retrySync : null };
}
