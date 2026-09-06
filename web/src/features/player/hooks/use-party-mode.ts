import { useCallback, useEffect, useMemo, useRef } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";
import type { components } from "@/types/api";

import { useCurrentUser } from "@/hooks/use-auth";
import { attemptPlay } from "@/features/player/lib/player-utils";
import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { strings } from "@/lib/strings";
import { usePartyControl, usePartyLeave } from "@/features/party/hooks/use-party-actions";
import { usePartyDetail } from "@/features/party/hooks/use-party-detail";
import { usePartyRoom } from "@/features/party/hooks/use-party-room";
import type { PartyRoomStatus } from "@/features/party/hooks/use-party-room";
import { PARTY_DRIFT_TOLERANCE_SECONDS } from "@/features/party/lib/party-constants";
import type { PartyEndReason, PartyMember, PartySeat, PartySessionInfo, PartyState, PartyTransport } from "@/features/party/lib/party-types";

type ControlAction = components["schemas"]["ControlAction"];

/** Paused followers snap to the server anchor beyond this much drift. Pauses
 *  are transitions — every client must sit at the same frame — and the
 *  heartbeat stops while paused, so a small band is all that is needed to
 *  absorb event timing; the visual difference of < 0.5 s is imperceptible. */
const PARTY_PAUSE_SNAP_SECONDS = 0.5;

/** Stable empty seat list while no room is active — a fresh `[]` per render
 *  would churn the player context value on every position tick. */
const EMPTY_SEATS: PartySeat[] = [];

interface UsePartyModeParams {
  partyId: string;
  /** The item this player is playing — the party must belong to it. A
   *  `?party=` for a DIFFERENT item (stale share, forged URL) is dropped. */
  itemId: string;
  videoRef: RefObject<HTMLVideoElement | null>;
  autoPlayRef: RefObject<boolean>;
  pendingSeekRef: RefObject<number | null>;
  dispatch: MediaDispatch;
  setStartSeconds: Dispatch<SetStateAction<number | null>>;
}

export interface PartyModeController {
  active: boolean;
  /** True when the party detail proved the party belongs to a DIFFERENT item
   *  than the one this player is playing — party mode was dropped and the
   *  caller should clear the party id (coherence guard). */
  itemMismatch: boolean;
  /** Room state (lobby/live) — null until the detail loads. */
  state: PartyState | null;
  /** Probed item duration from the party detail (0 while unprobed/Lobby). */
  durationSeconds: number;
  /** Room status (connecting/connected/evicted/ended). */
  status: PartyRoomStatus;
  endedReason: PartyEndReason | null;
  /** Latest authoritative transport snapshot, or null in the Lobby / before
   *  the first event (fresh detail responses carry it when Live). */
  transport: PartyTransport | null;
  pausedBy: PartyMember | null;
  seats: PartySeat[];
  /** True once the room has a shared session AND the caller's seat is gone or
   *  the room ended badly — the player shows a failure overlay with rejoin
   *  copy instead of the generic retry. */
  failureMessage: string | null;
  /** The party's server-composed display label (`party.item_title` —
   *  `party_item_label` in the service) — the single title source the lobby
   *  and nav use; the player top bar adopts it so titles cannot diverge. */
  itemTitle: string | null;
  /** A transport-control POST (play/pause/seek intent) is in flight — the
   *  resume CTA disables to prevent double intents while it is. */
  controlPending: boolean;
  /** The shared session the attach path should use (null until Live). */
  session: PartySessionInfo | null;
  hlsUrl: string | null;
  /** Send a transport-control intent (play/pause/seek) — last writer wins. */
  send: (action: ControlAction) => void;
  /** Explicit leave: POST leave, then drop the room (SSE close is the
   *  departure signal when the tab/app just goes away). */
  leave: () => Promise<void>;
}

/**
 * Player party mode (MAR-049, plan §10.3): the server-authoritative side of
 * the player. The server owns the timeline; this hook turns the room's
 * transport events into element commands and turns local transport actions
 * into control POSTs. The provider keeps owning the attach/error machinery —
 * this hook supplies the session/hlsUrl the attach effect keys on, so a
 * re-mint (new session id) re-runs the existing re-anchor path unchanged.
 */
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
  // Coherence guard (gauntlet L13): a party is single-item — a stale or
  // forged `?party=` on a DIFFERENT item's player URL must never attach this
  // player to another item's shared session. Unknown while the detail is
  // still loading (no false negatives on entry); the player then plays solo.
  const itemMismatch =
    partyId.length > 0 && detail != null && itemId.length > 0 && detail.item_id !== itemId;
  // The room id the lower hooks act on: empty when solo OR when the party
  // was dropped on the coherence mismatch (no detail fetches, no SSE, no
  // transport). usePartyDetail above stays keyed to the raw partyId so the
  // mismatch can be proven at all.
  const roomId = partyId.length > 0 && !itemMismatch ? partyId : "";
  const active = roomId.length > 0;
  const { status, endedReason } = usePartyRoom(roomId);
  const control = usePartyControl();
  const leaveMutation = usePartyLeave();

  const transport = active ? (detail?.transport ?? null) : null;
  const session = transport?.session ?? null;
  // Presence = CONNECTED seats — people whose player's room SSE is open and
  // syncing. A member who left the player (even one parked on the live
  // lobby) has no armed seat and must not show as watching (MAR-049).
  // Memoized on the SEATS identity, not the whole detail row: the 1 Hz
  // transport merge replaces only `transport`, so `detail.seats` keeps its
  // identity across heartbeats — keying on `detail` would hand the provider
  // a fresh seats array every second and re-render the entire memoized
  // player chrome at 1 Hz for the whole session (gauntlet M7). Seat changes
  // arrive as `party.updated` → a fresh `detail.seats` → the memo updates.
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

  /* ---- Session re-anchor wiring. The party session is the attach input:
     media time 0 == session_start_seconds, and the pending seek lands at the
     server anchor (position − window start) once the element can play — a
     fresh start anchors at 0 (no-op), a live join at the current position, a
     re-mint at the new window. Runs once per session id. ---- */
  const appliedSessionRef = useRef<string | null>(null);
  useEffect(() => {
    if (!active || !session || appliedSessionRef.current === session.session_id) return;
    appliedSessionRef.current = session.session_id;
    autoPlayRef.current = transport?.playing ?? false;
    pendingSeekRef.current = Math.max(0, (transport?.position_seconds ?? session.session_start_seconds) - session.session_start_seconds);
    setStartSeconds(session.session_start_seconds);
    // Publish the server anchor as the initial position. A PAUSED room is
    // heartbeat-silent, so nothing after the join ever fires a timeupdate —
    // without this the scrubber would sit at its initial 00:00 even when the
    // frame is already at the party position (MAR-049). A playing join gets
    // the same head start; timeupdate takes over from there.
    dispatch({ type: "position", position: transport?.position_seconds ?? session.session_start_seconds });
  }, [active, session, transport, autoPlayRef, pendingSeekRef, setStartSeconds, dispatch]);

  /* ---- Element application (server → element). Runs per transport event:
     transitions and heartbeats arrive as the same shape, so one rule covers
     both — apply the play/pause state, and correct the element whenever the
     server anchor differs from the local position beyond the band (drift
     while playing; a small snap while paused, since pauses re-anchor
     everyone and the heartbeat is quiet then). In-window seeks by others
     are just anchor jumps > tolerance → the same snap. ---- */
  useEffect(() => {
    if (!active || !transport?.session) return;
    const video = videoRef.current;
    if (!video) return;
    const mediaAnchor = transport.position_seconds - transport.session.session_start_seconds;
    if (mediaAnchor < 0) return;
    const { playing } = transport;
    try {
      if (playing) {
        // Heartbeats arrive every second while playing; a plain
        // `video.play()` on an already-playing element is a no-op DOM call
        // per second per member — only re-issue play while paused (a play
        // transition echo, or the element stalled behind us).
        if (video.paused) {
          void attemptPlay(video)?.catch(() => {
            // Autoplay blocked or the element isn't ready — the play overlay
            // stays up; a user gesture retries via the same path.
          });
        }
      } else {
        video.pause();
      }
    } catch {
      // jsdom's media element has no play/pause implementation.
    }
    // Seek only once metadata exists — a pre-metadata currentTime write is a
    // no-op in some engines (same guard as the solo transport).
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
    // The element isn't ready yet. A PAUSED room is heartbeat-silent — if
    // this transport is the last one before the media becomes ready (a live
    // join of a paused party), arm one shot so the element still lands at the
    // paused position once it can play (MAR-049). A PLAYING room needs no
    // listener: its 1 Hz heartbeats keep re-running this effect and snap as
    // soon as metadata exists — arming here would add/remove a listener on
    // every beat (gauntlet L11). Cleaned up on every re-run, so a later
    // transport re-arms with its own fresher anchor.
    if (playing) return;
    video.addEventListener("canplay", snap);
    return () => video.removeEventListener("canplay", snap);
  }, [active, transport, videoRef]);

  /* ---- Failure surfacing. A live room without the caller's seat (evicted
     by grace/other-device leave, or a direct URL load by a non-member) and a
     room that ended badly (stream_failed) both stop playback with an overlay
     whose only action is rejoin/back — never an auto-retry against a dead
     room. item_completed is NOT a failure: the shared session played to the
     end and the tail (ENDLIST) plays out into the normal ended/NextUp flow.
     A room still in its Lobby shows no failure — the provider redirects to
     the lobby page instead. ---- */
  useEffect(() => {
    if (!active) {
      appliedSessionRef.current = null;
      return;
    }
    if (endedReason === "stream_failed") {
      // The shared session is gone — surface the party-specific failure so
      // the overlay doesn't offer a solo retry that would silently remint.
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
          // A failed intent may mean the cached transport is stale (the room
          // resumed or ended behind an SSE hiccup) — refetch the detail so
          // the UI reconciles instead of showing a stuck paused card. The
          // card itself stays up for a plain retry while the server is down.
          onError: () => {
            void refetchDetail();
          },
        },
      );
    },
    [control, roomId, refetchDetail],
  );

  const leave = useCallback(async () => {
    if (!roomId) return;
    try {
      await leaveMutation.mutateAsync(roomId);
    } catch {
      // The room may already be gone — departure still happens client-side.
    }
  }, [leaveMutation, roomId]);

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
    itemTitle: detail?.item_title ?? null,
    controlPending: control.isPending,
    session,
    hlsUrl,
    send,
    leave,
  };
}
