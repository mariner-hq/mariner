import { useCallback, useEffect, useMemo, useRef } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";
import type { components } from "@/types/api";

import { useCurrentUser } from "@/hooks/use-auth";
import { attemptPlay } from "@/features/player/lib/player-utils";
import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { strings } from "@/lib/strings";
import { usePartyControl } from "@/features/party/hooks/use-party-actions";
import { usePartyDetail } from "@/features/party/hooks/use-party-detail";
import { usePartyRoom } from "@/features/party/hooks/use-party-room";
import type { PartyRoomStatus } from "@/features/party/hooks/use-party-room";
import { PARTY_DRIFT_TOLERANCE_SECONDS } from "@/features/party/lib/party-constants";
import type { PartyEndReason, PartyMember, PartySeat, PartySessionInfo, PartyState, PartyTransport } from "@/features/party/lib/party-types";

type ControlAction = components["schemas"]["ControlAction"];

/** Paused followers snap beyond this much drift; pauses re-anchor everyone and
 *  the heartbeat is quiet, so a small band absorbs event timing. */
const PARTY_PAUSE_SNAP_SECONDS = 0.5;

/** Stable empty seat list — a fresh `[]` would churn the player context on
 *  every position tick. */
const EMPTY_SEATS: PartySeat[] = [];

interface UsePartyModeParams {
  partyId: string;
  /** A `?party=` for a DIFFERENT item (stale share, forged URL) is dropped. */
  itemId: string;
  videoRef: RefObject<HTMLVideoElement | null>;
  autoPlayRef: RefObject<boolean>;
  pendingSeekRef: RefObject<number | null>;
  dispatch: MediaDispatch;
  setStartSeconds: Dispatch<SetStateAction<number | null>>;
}

export interface PartyModeController {
  active: boolean;
  /** The detail proved this is a DIFFERENT item — the caller clears the id. */
  itemMismatch: boolean;
  /** Null until the detail loads. */
  state: PartyState | null;
  /** Probed item duration from the party detail (0 while unprobed/Lobby). */
  durationSeconds: number;
  status: PartyRoomStatus;
  endedReason: PartyEndReason | null;
  /** Latest authoritative snapshot; null in the Lobby or before the first event. */
  transport: PartyTransport | null;
  pausedBy: PartyMember | null;
  seats: PartySeat[];
  /** Set when the seat is gone or the room failed — show rejoin copy, not retry. */
  failureMessage: string | null;
  retrySync: (() => void) | null;
  /** The server-composed title the lobby and nav use, so titles cannot diverge. */
  itemTitle: string | null;
  controlPending: boolean;
  /** Null until Live. */
  session: PartySessionInfo | null;
  hlsUrl: string | null;
  send: (action: ControlAction) => void;
}

/** Player party mode: the server owns the timeline — this hook turns
 *  transport events into element commands and local actions into control POSTs,
 *  and supplies the session/hlsUrl the attach effect keys on. */
export function usePartyMode({
  partyId,
  itemId,
  videoRef,
  autoPlayRef,
  pendingSeekRef,
  dispatch,
  setStartSeconds,
}: UsePartyModeParams): PartyModeController {
  const { data: me } = useCurrentUser();
  const { data: detail, refetch: refetchDetail } = usePartyDetail(partyId);
  // A party is single-item: a stale or forged `?party=` on a DIFFERENT item's
  // player must never attach to another item's session. Unknown while the detail
  // loads, so entry has no false negatives.
  const itemMismatch =
    partyId.length > 0 && detail != null && itemId.length > 0 && detail.item_id !== itemId;
  // Empty when solo or when the party was dropped on the coherence mismatch.
  // usePartyDetail stays keyed to the raw partyId so the mismatch can be proven.
  const roomId = partyId.length > 0 && !itemMismatch ? partyId : "";
  const active = roomId.length > 0;
  const { status, endedReason, retrySync } = usePartyRoom(roomId);
  const control = usePartyControl();

  const transport = active ? (detail?.transport ?? null) : null;
  const session = transport?.session ?? null;
  // Presence = CONNECTED seats; someone who left the player has no armed seat
  // and must not show as watching. Memoized on the seats identity, not the whole
  // detail row: the 1 Hz merge replaces only `transport`, so keying on `detail`
  // would re-render the entire memoized player chrome every second.
  const seatsSource = active ? detail?.seats : undefined;
  const seats = useMemo(
    () => (active && seatsSource ? seatsSource.filter((seat) => seat.connected) : EMPTY_SEATS),
    [active, seatsSource],
  );
  const pausedBy = transport?.paused_by ?? null;
  const hlsUrl = session ? `/api/v1/hls/${session.session_id}/master.m3u8` : null;
  const state = active ? ((detail?.state ?? null) as PartyState | null) : null;
  const durationSeconds = active ? (detail?.duration_seconds ?? 0) : 0;

  const myUserId = me?.id ?? "";
  const isMember =
    detail != null && myUserId.length > 0 && detail.seats.some((seat) => seat.user_id === myUserId);
  const isLive = detail?.state === "live";

  /* ---- Session re-anchor wiring. Media time 0 == session_start_seconds, so a
     fresh start anchors at 0, a live join at the current position, a re-mint at
     the new window; runs once per session id. ---- */
  const appliedSessionRef = useRef<string | null>(null);
  useEffect(() => {
    if (!active || !session) return;
    // Manifest readiness can lag a pause within the same session.
    autoPlayRef.current = transport?.playing ?? false;
    if (appliedSessionRef.current === session.session_id) return;
    appliedSessionRef.current = session.session_id;
    pendingSeekRef.current = Math.max(0, (transport?.position_seconds ?? session.session_start_seconds) - session.session_start_seconds);
    setStartSeconds(session.session_start_seconds);
    // Publish the server anchor as the initial position — a paused room is
    // heartbeat-silent, so the scrubber would otherwise sit at 00:00.
    dispatch({ type: "position", position: transport?.position_seconds ?? session.session_start_seconds });
  }, [active, session, transport, autoPlayRef, pendingSeekRef, setStartSeconds, dispatch]);

  /* ---- Element application (server → element). Transitions and heartbeats share
     one shape: apply play/pause, then correct the element when the server anchor
     differs beyond the band — drift while playing, a small snap while paused. ---- */
  useEffect(() => {
    if (!active || !transport?.session) return;
    const video = videoRef.current;
    if (!video) return;
    const mediaAnchor = transport.position_seconds - transport.session.session_start_seconds;
    if (mediaAnchor < 0) return;
    const { playing } = transport;
    try {
      if (playing) {
        // Heartbeats arrive every second while playing; play() on an already-
        // playing element would be a no-op DOM call per member per second.
        if (video.paused) {
          void attemptPlay(video)?.catch(() => {
            // Autoplay blocked or the element isn't ready — the play overlay stays
            // up; a user gesture retries via the same path.
          });
        }
      } else {
        video.pause();
      }
    } catch {
      // jsdom's media element has no play/pause implementation.
    }
    // Seek only once metadata exists — a pre-metadata currentTime write is a no-op
    // in some engines (same guard as the solo transport).
    const snap = () => {
      if (video.readyState === 0) return;
      const tolerance = playing ? PARTY_DRIFT_TOLERANCE_SECONDS : PARTY_PAUSE_SNAP_SECONDS;
      if (Math.abs(video.currentTime - mediaAnchor) > tolerance) {
        try {
          video.currentTime = Math.max(0, mediaAnchor);
        } catch {
          // Pre-metadata seek — nothing to do.
        }
      }
    };
    if (video.readyState > 0) {
      snap();
      return;
    }
    // A paused room is heartbeat-silent, so arm one `canplay` shot to land the
    // anchor; a playing room's 1 Hz heartbeats re-run this effect, so no listener.
    if (playing) return;
    video.addEventListener("canplay", snap);
    return () => video.removeEventListener("canplay", snap);
  }, [active, transport, videoRef]);

  /* ---- Failure surfacing. A live room without the caller's seat and a room
     that ended `stream_failed` both stop playback with an overlay whose only
     action is rejoin/back — never an auto-retry. `item_completed` is NOT a
     failure: the tail plays out into the normal ended/NextUp flow, and a Lobby
     shows no failure (the provider redirects). ---- */
  useEffect(() => {
    if (!active) {
      appliedSessionRef.current = null;
      return;
    }
    if (endedReason === "stream_failed") {
      // Surface the party failure so the overlay doesn't offer a solo retry that
      // would silently remint.
      dispatch({ type: "error", message: strings.party.streamFailed });
    }
  }, [active, endedReason, dispatch]);

  const failureMessage = !active
    ? null
    : status === "evicted" || (isLive && !isMember)
      ? strings.party.notAMember
      : endedReason === "stream_failed"
        ? strings.party.streamFailed
        : null;

  const send = useCallback(
    (action: ControlAction) => {
      if (!roomId) return;
      control.mutate(
        { partyId: roomId, action },
        {
          // A failed intent may mean the cached transport is stale (an SSE hiccup)
          // — refetch so the UI reconciles instead of showing a stuck paused card.
          onError: () => {
            void refetchDetail();
          },
        },
      );
    },
    [control, roomId, refetchDetail],
  );

  return {
    active,
    itemMismatch,
    state,
    durationSeconds,
    status,
    endedReason,
    transport,
    pausedBy,
    seats,
    failureMessage,
    retrySync,
    itemTitle: detail?.item_title ?? null,
    controlPending: control.isPending,
    session,
    hlsUrl,
    send,
  };
}
