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
  PartyUpdatedEvent,
} from "@/features/party/lib/party-types";
import { fetchPartyDetail, usePartyDetail } from "@/features/party/hooks/use-party-detail";
import { PARTY_CHAT_CACHE_MAX } from "@/features/party/lib/party-constants";

/** Subscribes to the party room's SSE, merges events into the cached detail
 *  row, and reports eviction when a reconnect proves the seat is gone. */

export type PartyRoomStatus = "connecting" | "connected" | "evicted" | "ended";

/** A reconnect refetch result: `fresh` carries the new detail, `gone` is a
 *  definitive no-room verdict, and `transient` is an error the browser retries. */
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
}

export function mergePartyEvent(
  current: PartyDetail,
  event: PartyUpdatedEvent | { event: "party.transport"; transport: PartyDetail["transport"] } | { event: "party.live"; transport: PartyDetail["transport"] },
): PartyDetail {
  switch (event.event) {
    case "party.updated":
      return { ...current, state: event.state, seats: event.seats, transport: event.transport };
    case "party.live":
      return { ...current, state: "live", transport: event.transport };
    case "party.transport":
      return { ...current, transport: event.transport };
  }
}

/** Appends to the chat cache, bounded by the server ring's depth; reconnect
 *  backfill replaces the cache rather than appending. */
export function appendPartyChat(
  current: PartyChatMessage[] | undefined,
  message: PartyChatMessage,
): PartyChatMessage[] {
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
  const refreshGeneration = useRef(0);
  const invalidateRefresh = useCallback(() => { refreshGeneration.current++; }, []);

  /** Refetch and apply the detail, distinguishing a definitive gone verdict
   *  from a transient blip the browser will retry. */
  const refreshDetail = useCallback(async (): Promise<PartyDetailRefresh> => {
    const generation = ++refreshGeneration.current;
    try {
      const fresh = await fetchPartyDetail(partyId);
      if (generation !== refreshGeneration.current) return { kind: "transient" };
      queryClient.setQueryData(partyKeys.detail(partyId), fresh);
      // Backfill REPLACES the ring (the SSE may already have delivered some
      // of these); messages newer than the ring snapshot are re-merged so
      // none is lost.
      const ringMaxId = fresh.recent_chat.length > 0 ? fresh.recent_chat[fresh.recent_chat.length - 1].id : -1;
      queryClient.setQueryData(partyKeys.chat(partyId), (prev?: PartyChatMessage[]) => {
        const newer = (prev ?? []).filter((m) => m.id > ringMaxId);
        return [...fresh.recent_chat, ...newer].slice(-PARTY_CHAT_CACHE_MAX);
      });
      return { kind: "fresh", detail: fresh };
    } catch (error) {
      if (generation !== refreshGeneration.current) return { kind: "transient" };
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
        queryClient.setQueryData(partyKeys.detail(partyId), (prev?: PartyDetail) =>
          prev ? mergePartyEvent(prev, event) : prev,
        );
        // A live event that drops the caller's seat is terminal even while
        // the connection is open, so the UI flips at once.
        if (event.event === "party.updated" && !event.seats.some((seat) => seat.user_id === myUserId)) {
          invalidateRefresh();
          setStatus("evicted");
          closePartyStream(partyId);
        }
        break;
      }
      case "party.ended": {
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
    const offOpen = onPartyOpen(partyId, () => {
      setStatus("connected");
      // Reconcile on every open: the connect-arm broadcast precedes this
      // subscriber, so a pre-connect snapshot never shows the caller connected.
      void refreshDetail();
    });
    const offError = onPartyError(partyId, () => {
      // One refetch per error; only a definitive answer evicts, while a
      // transient failure leaves the seat alone while the stream retries.
      if (endedRef.current) return; // the room's close is expected after party.ended
      void refreshDetail().then((result) => {
        if (result.kind === "gone") {
          // A gone room while the caller holds a seat means the room ended,
          // not that the seat was evicted; read it as ended so the tail plays.
          endedRef.current = true;
          setEndedReason("item_completed");
          setStatus("ended");
          closePartyStream(partyId);
          return;
        }
        const seatPresent =
          result.kind === "fresh" && result.detail.seats.some((seat) => seat.user_id === myUserId);
        if (result.kind === "fresh" && !seatPresent) {
          setStatus("evicted");
          closePartyStream(partyId);
        }
      });
    });
    return () => {
      invalidateRefresh();
      offOpen();
      offError();
    };
  }, [partyId, subscribed, refreshDetail, invalidateRefresh, myUserId]);

  return { status: effectiveStatus, endedReason };
}
