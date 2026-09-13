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

/**
 * The room-channel consumer hook (plan §10.2). Owns:
 *
 * 1. The per-party SSE subscription (only while the caller is a member — the
 *    route 404s non-members by design).
 * 2. Cache merges: `party.updated`/`party.live`/`party.transport` update the
 *    `partyKeys.detail` row so every `usePartyDetail` consumer (lobby,
 *    overlay) reflects the room without its own polling.
 * 3. Reconnect recovery: the connection itself is the server-side reconnect
 *    signal, so on open/error the hook refetches the detail and applies the
 *    snapshot — missed events are recovered within one heartbeat. NEVER a
 *    join POST (join only creates a NEW seat).
 * 4. Eviction surfacing: a browser EventSource retries a 404 forever without
 *    telling the page, so on SSE error the hook refetches the detail; when
 *    the caller's seat is gone (or the party is), it stops the stream and
 *    returns `evicted`/`ended` instead of an infinite silent retry loop. A
 *    transient refetch failure (network blip, 5xx) NEVER evicts — the
 *    browser's own retry is the recovery path for those.
 *
 * Transport/live/ended events are forwarded to the optional `onEvent`
 * handler for the player's imperative media work; everything else reads the
 * merged detail query.
 */

export type PartyRoomStatus = "connecting" | "connected" | "evicted" | "ended";

/** The outcome of a reconnect detail refetch: `fresh` carries the new detail,
 *  `gone` is a definitive "no room / not viewable" verdict, and `transient`
 *  is a network or server error the browser will retry. */
export type PartyDetailRefresh =
  | { kind: "fresh"; detail: PartyDetail }
  | { kind: "gone" }
  | { kind: "transient" };

/** Classify a party-detail fetch failure (pure). Only 404/403 — the server's
 *  "not_found"/"forbidden" codes — mean the room or its item is gone or no
 *  longer viewable, which is permanent for this room id. Everything else
 *  (network failure, 5xx) is transient and must not evict a member whose seat
 *  is presumably still there. */
export function classifyPartyDetailError(error: unknown): "gone" | "transient" {
  if (isApiError(error) && (error.code === "not_found" || error.code === "forbidden")) {
    return "gone";
  }
  return "transient";
}

export interface UsePartyRoomResult {
  /** "connecting" until the first SSE open, then "connected"; "evicted"
   *  (seat lost / party gone) and "ended" (party.ended received) are
   *  terminal — the stream is stopped and the caller surfaces UI. */
  status: PartyRoomStatus;
  endedReason: PartyEndReason | null;
}

/** Merge one room event into the cached detail row (pure — unit-testable). */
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

/** Append one room-chat message to the chat cache (pure — unit-testable).
 *  Bounded by the server ring's depth so a burst can never grow the cache
 *  without limit; the ring backfill on reconnect REPLACES the cache instead. */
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
  // The seat is the caller's only if they appear in the seat list — a detail
  // fetch succeeds for any viewer of the item (lobby is a view), so the SSE
  // (membership-gated server-side) must not open for non-members.
  const isMember =
    detail != null && myUserId.length > 0 && detail.seats.some((seat) => seat.user_id === myUserId);

  // An eviction is terminal only while the caller's seat is gone: a join mints
  // a NEW seat under the SAME party id, and that fresh seat must re-open the
  // stream (otherwise it never arms and the sweep retires it). Derived, not
  // stored — the raw status changes only when the room does.
  const effectiveStatus: PartyRoomStatus = status === "evicted" && isMember ? "connecting" : status;

  // Latest-event handler through a ref (same pattern as useSseEvents).
  const onEventRef = useRef(onEvent);
  useEffect(() => {
    onEventRef.current = onEvent;
  }, [onEvent]);

  // True once `party.ended` was processed — the room is over and its stream
  // close is EXPECTED. The SSE error handler must not let that close flip the
  // terminal state to evicted: the server drops the connection right after
  // delivering `party.ended`, the browser's error/retry may fire before React
  // closes the EventSource, and a 404 refetch of the removed room would
  // otherwise surface the blocking eviction overlay at end-of-item.
  const endedRef = useRef(false);

  /** Refetch the detail and apply the snapshot (reconnect recovery). Reports
   *  WHY a fetch failed so the caller can tell a definitive eviction (room
   *  gone / not viewable) from a transient blip (network, 5xx) that the
   *  browser's reconnect will retry. */
  const refreshDetail = useCallback(async (): Promise<PartyDetailRefresh> => {
    try {
      const fresh = await fetchPartyDetail(partyId);
      queryClient.setQueryData(partyKeys.detail(partyId), fresh);
      // Chat backfill rides the same fetch: a reconnect (or a first connect
      // to an already-live room) must REPLACE the ring, never append over it
      // — the SSE may have delivered some of these messages already, and
      // appending would duplicate them. Messages that arrived between the
      // fetch and this write (ids past the ring snapshot) are re-merged so
      // the tiny race never drops a live message from the feed.
      const ringMaxId = fresh.recent_chat.length > 0 ? fresh.recent_chat[fresh.recent_chat.length - 1].id : -1;
      queryClient.setQueryData(partyKeys.chat(partyId), (prev?: PartyChatMessage[]) => {
        const newer = (prev ?? []).filter((m) => m.id > ringMaxId);
        return [...fresh.recent_chat, ...newer].slice(-PARTY_CHAT_CACHE_MAX);
      });
      return { kind: "fresh", detail: fresh };
    } catch (error) {
      return classifyPartyDetailError(error) === "gone" ? { kind: "gone" } : { kind: "transient" };
    }
  }, [partyId, queryClient]);

  // Reset the terminal statuses when the room changes (new party id).
  useEffect(() => {
    setStatus("connecting");
    setEndedReason(null);
    endedRef.current = false;
  }, [partyId]);

  // The subscription IS the seat's watching liveness server-side: the SSE
  // route arms the seat (clears the grace clock) on connect. Pages that show
  // a LIVE room without the player — the lobby hub — pass `watching: false`
  // so their mere presence does NOT arm the seat: a member parked on the
  // live lobby is not watching, so the seat keeps the disconnect-grace clock
  // and decays instead of counting as a phantom watcher or keeping the room
  // alive forever. Pre-live lobbies DO arm (the seat is genuinely
  // present there, waiting for Start) — the default.
  const watching = options?.watching ?? true;

  // The event subscription itself. Terminal statuses stop delivery — a dead
  // room must not keep a connection open (the browser would retry forever).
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
        // A seat drop for the caller (sweep eviction, connect-gate eviction,
        // revocation) is terminal even while the connection is still open —
        // the server also closes the stream (its per-event membership
        // re-check), and this covers the merge path so the UI flips to the
        // evicted state at once.
        if (event.event === "party.updated" && !event.seats.some((seat) => seat.user_id === myUserId)) {
          setStatus("evicted");
          closePartyStream(partyId);
        }
        break;
      }
      case "party.ended": {
        endedRef.current = true;
        setEndedReason(event.reason);
        setStatus("ended");
        break;
      }
      case "party.chat": {
        // Chat NEVER merges into the detail row: the cache keeps messages
        // bounded and off the seat/transport render path (the player chrome
        // subscribes through its own `usePartyChat` observer).
        queryClient.setQueryData(partyKeys.chat(partyId), (prev?: PartyChatMessage[]) =>
          appendPartyChat(prev, event.message),
        );
        break;
      }
    }
    onEventRef.current?.(event);
  });

  // Reconnect recovery + eviction detection, wired to the connection itself.
  // Registered unconditionally while a connection exists (the callbacks no-op
  // while no connection exists for the id) — and never for a page that
  // deliberately does not arm the seat (the live-room lobby hub).
  useEffect(() => {
    if (!subscribed) return;
    const offOpen = onPartyOpen(partyId, () => {
      setStatus("connected");
      // Reconcile on EVERY open, including the first: the server arms the seat
      // and broadcasts `party.updated` before this connection subscribes, so
      // the pre-connect snapshot can never show the caller connected — and any
      // change missed during a gap is recovered here.
      void refreshDetail();
    });
    const offError = onPartyError(partyId, () => {
      // One refetch per error is enough — the browser already backs off. Only
      // a DEFINITIVE answer evicts: the room is gone/unviewable (404/403), or
      // a fresh detail no longer carries the caller's seat. A transient
      // failure (wifi blip, 5xx) leaves the status alone — the seat is
      // presumably still there and the browser keeps retrying.
      if (endedRef.current) return; // the room's close is expected after party.ended
      void refreshDetail().then((result) => {
        if (result.kind === "gone") {
          // The ROOM is gone. This handler only runs while the caller holds a
          // seat, and a seat eviction never removes the room (the refetch
          // would return live detail without the caller's seat) — so a gone
          // verdict means the room ENDED. If the terminal party.ended was
          // lost in the SSE close race at removal, read the absence as ENDED
          // so the tail plays out instead of the blocking "no longer in this
          // party" eviction overlay.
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
      offOpen();
      offError();
    };
  }, [partyId, subscribed, refreshDetail, myUserId]);

  return { status: effectiveStatus, endedReason };
}
