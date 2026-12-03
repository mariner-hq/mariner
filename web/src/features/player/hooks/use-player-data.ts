import { useMemo } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";

import { assertOk, isApiError } from "@/lib/api";
import { client } from "@/lib/client";
import { selectChapters } from "@/features/player/lib/chapters";
import { clientSessionId } from "@/features/player/lib/client-session";
import type { PlaybackMode } from "@/features/player/lib/direct-play";
import { itemKeys, playerKeys, showKeys } from "@/lib/query-keys";
import { useTechnicalInfo } from "@/hooks/use-items";

/* ------------------------------------------------------------------ */
/*  Player data-fetching hooks */
/* ------------------------------------------------------------------ */

/** The player's per-item data fetches — session minting, subtitle tracks,
 *  trickplay manifests, up-next and playback state. Split out of the provider
 *   so the provider owns the playback
 *  lifecycle, not the fetching. */

/** Every player query is session-scoped: the player owns its session state,
 *  so tab refocus must not refetch (a refetch is pure waste at best, and for
 *  the HLS session it re-minted and seeked playback back — the bug this
 *  rule exists for). Spread into every query below. */
const SESSION_SCOPED = { refetchOnWindowFocus: false } as const;

export function useHlsSession(
  itemId: string,
  startSeconds: number | null,
  mode: PlaybackMode,
  /** Party mode mints nothing: the shared session comes from the
   *  room transport, not a per-client `/items/{id}/hls` call. */
  partyMode = false,
) {
  return useQuery({
    queryKey: playerKeys.hls(itemId, startSeconds),
    queryFn: async () =>
      assertOk(
        await client.streaming.items.hls.get(itemId, {
          start_seconds: startSeconds ?? 0,
          client_session_id: clientSessionId(),
        }),
      ),
    // Sessions expire server-side — reopening the player must re-mint one.
    // Direct play mints nothing: only run the query in HLS mode once the
    // playback mode has been decided.
    enabled: itemId.length > 0 && startSeconds !== null && mode === "hls" && !partyMode,
    staleTime: 0,
    // A session is a LIVE server resource: refocusing the tab must NOT
    // re-mint it. The default refetchOnWindowFocus would fetch a new session
    // on every return to the tab, re-attaching the video at the session start
    // and seeking playback back to the resume/seek target.
    ...SESSION_SCOPED,
    // A 503 means the transcode slot is momentarily held by another session
    // (e.g. another tab under the concurrency cap) — the server frees it
    // when that session ends, so wait it out instead of surfacing the
    // failure overlay. Other errors keep the single retry.
    retry: (failureCount, error) =>
      isApiError(error) && error.code === "service_unavailable" ? failureCount < 5 : failureCount < 1,
    retryDelay: (attempt) => 1_000 + attempt * 1_500,
  });
}

export function useSubtitleTracks(itemId: string) {
  return useQuery({
    queryKey: playerKeys.subtitles(itemId),
    queryFn: async () => assertOk(await client.subtitles.items.subtitles.get(itemId)),
    enabled: itemId.length > 0,
    // Tracks don't change mid-session; a 5-minute stale window is plenty.
    staleTime: 5 * 60_000,
    ...SESSION_SCOPED,
  });
}

export function useTrickplayManifest(itemId: string) {
  return useQuery({
    queryKey: playerKeys.trickplay(itemId),
    queryFn: async () => assertOk(await client.items.trickplay.get(itemId)),
    enabled: itemId.length > 0,
    // A 404 kicks off on-demand generation server-side (~10s on hardware
    // decode). Poll every 5 seconds (12 attempts ≈ 1 minute of coverage) so
    // the preview appears DURING the first watch — generation is item-aware
    // and runs even while this item plays, and per-item dedup makes each
    // extra 404 a cheap no-op (never a duplicate full-file decode). Then give
    // up quietly (slow/software-decode boxes); the preview simply hides.
    staleTime: 5 * 60_000,
    retry: 12,
    retryDelay: 5_000,
    ...SESSION_SCOPED,
  });
}

/** Skip intro/credits markers for the current item. Always 200 (possibly
 *  empty) — an error is treated as "no markers" and the pill hides quietly.
 *  Trickplay parity: the server enqueues background detection on first read
 *  (single enqueue path, D-10); while the season is unanalyzed/pending we
 *  poll every 5 s across a ~1-minute elapsed window so a first-watch pill
 *  can appear mid-episode, then give up quietly — completed/failed stop the
 *  polling. The markers query itself is otherwise 5-min stale like trickplay's
 *  manifest. */
const MARKER_POLL_SECONDS = 5_000;
const MARKER_POLL_ATTEMPTS = 12;
// The elapsed-window give-up: ~1 minute of coverage, keyed by item id. (An
// attempt counter drifted for long-lived sessions; a wall-clock window is
// mount-independent, so re-mounting the query doesn't restart the clock.)
const MARKER_POLL_WINDOW_MS = MARKER_POLL_SECONDS * MARKER_POLL_ATTEMPTS;

/** When the current item's poll window opened (Date.now()), so a long-lived
 *  player session doesn't poll forever for a season that never resolves
 *  (analysis disabled, or a permanently failed row). The window opens the
 *  first time the interval callback sees the item in a polling state, and
 *  resets when the item changes. */
let markerPoll = { itemId: "", pollStartedAt: 0 };

export function useMarkers(itemId: string) {
  return useQuery({
    queryKey: playerKeys.markers(itemId),
    queryFn: async () => {
      try {
        return assertOk(await client.items.markers.get(itemId));
      } catch {
        // 503 (markers disabled) or any failure → no pill, never an error.
        return null;
      }
    },
    enabled: itemId.length > 0,
    staleTime: 5 * 60_000,
    refetchInterval: (query) => {
      const status = query.state.data?.analysis_status;
      // Terminal (or a failed fetch → no data) is not polling: never open the
      // clock for it, and never schedule another poll.
      if (status !== "absent" && status !== "pending") return false;
      // First time the interval sees this item polling: open the window here
      // so a query mounted fresh in a completed state never starts the clock.
      if (markerPoll.itemId !== itemId) {
        markerPoll = { itemId, pollStartedAt: Date.now() };
      }
      if (Date.now() - markerPoll.pollStartedAt >= MARKER_POLL_WINDOW_MS) return false;
      return MARKER_POLL_SECONDS;
    },
    ...SESSION_SCOPED,
  });
}

export function useNextUp(itemId: string, enabled = true) {
  return useQuery({
    queryKey: playerKeys.nextUp(itemId),
    queryFn: async () => {
      try {
        return assertOk(await client.playback.items.next_up.get(itemId));
      } catch {
        // 204 (no next episode) or 404 — the card simply doesn't render.
        return null;
      }
    },
    // Party mode never queries up-next: a party is single-item with
    // no queue — see the PlayerShell render gate for the stale-cache case.
    enabled: itemId.length > 0 && enabled,
    staleTime: 60_000,
    ...SESSION_SCOPED,
  });
}

export function usePlaybackState(itemId: string, enabled = true) {
  return useQuery({
    queryKey: playerKeys.playbackState(itemId),
    queryFn: async () => {
      try {
        return assertOk(await client.playback.items.playback_state.get(itemId));
      } catch {
        // No saved row yet — nothing to resume from.
        return null;
      }
    },
    enabled: itemId.length > 0 && enabled,
    staleTime: 0,
    // The player writes its own position while open — a focus refetch would
    // race the local saves and is pure waste. The resume decision reads this
    // once, before playback starts.
    ...SESSION_SCOPED,
  });
}

/**
 * Every piece of server data the player needs, assembled in one place: the
 * item + its probe, the HLS session, subtitle tracks, trickplay, up-next
 * (+ its probe for the runtime), the saved playback position, the season
 * metadata, and the position-save mutation. Split out of the provider
 *  so the provider owns the playback lifecycle, not the fetching.
 */
export function usePlayerData(
  activeItemId: string,
  startSeconds: number | null,
  mode: PlaybackMode,
  /** Party mode: the minted HLS session is shadowed (the party's shared
   *  session drives attach); `hlsError`/`hlsLoading` stay false so the
   *  party's own loading/error states own the chrome. The up-next fetch is
   *  disabled too — a party has no queue, so no member is ever offered a
   *  solo advance to the next episode. */
  partyMode = false,
) {
  const { data: item, isLoading: itemLoading } = useQuery({
    queryKey: itemKeys.detail(activeItemId),
    queryFn: async () => assertOk(await client.items.getById.get(activeItemId)),
    enabled: activeItemId.length > 0,
    ...SESSION_SCOPED,
  });
  const {
    data: technicalInfo,
    isError: technicalInfoError,
    refetch: refetchTechnicalInfo,
  } = useTechnicalInfo(activeItemId);
  const {
    data: hlsSessionData,
    isLoading: hlsLoading,
    isError: hlsError,
    isFetching: hlsFetching,
    refetch: refetchHls,
  } = useHlsSession(activeItemId, startSeconds, mode, partyMode);
  // Party mode mints nothing — the shared session comes from the room
  // transport (shadow the stale solo row; its cleanup effect still ends any
  // real solo session when the mint is dropped).
  //
  // A session refetch (re-entry re-mint, error retry) is a re-mint in
  // flight: attaching to the still-cached PREVIOUS session would poll a
  // master.m3u8 whose server-side session may already be gone. Shadow it
  // until the fresh session lands so attach runs once, against the new id.
  const hlsSession = partyMode || hlsFetching ? undefined : hlsSessionData;
  const { data: subtitleTracks } = useSubtitleTracks(activeItemId);
  const { data: trickplay } = useTrickplayManifest(activeItemId);
  const { data: markers } = useMarkers(activeItemId);
  const chapters = useMemo(() => selectChapters(markers ?? null), [markers]);
  const { data: nextUp, isFetched: nextUpFetched } = useNextUp(activeItemId, !partyMode);
  // The up-next card's runtime comes from the probe, not the metadata value
  // (the app-wide rule) — fetched here (: chrome receives data via
  // the context, it doesn't fetch it itself).
  const { data: nextUpTechnical } = useTechnicalInfo(nextUp?.id ?? "");
  const nextUpDurationMinutes =
    nextUpTechnical?.summary?.duration_seconds != null
      ? Math.round(nextUpTechnical.summary.duration_seconds / 60)
      : undefined;
  // Party mode never offers the resume dialog (the shared session decides
  // the window) — skip the fetch entirely, like the HLS/next-up gates
  // (gauntlet L10): one wasted GET + row write-read per party entry.
  const { data: playbackState, isLoading: playbackStateLoading } = usePlaybackState(
    activeItemId,
    !partyMode,
  );

  // Season number for the current item's episode label (TV only). The item
  // response carries season_id, never the number — one cached fetch.
  const seasonId = item?.season_id ?? "";
  const { data: season } = useQuery({
    queryKey: showKeys.seasonDetail(seasonId),
    queryFn: async () => assertOk(await client.shows.seasons.getById.get(seasonId)),
    enabled: seasonId.length > 0,
    ...SESSION_SCOPED,
  });

  const nextUpSeasonId = nextUp?.season_id ?? "";
  const { data: nextUpSeason } = useQuery({
    queryKey: showKeys.seasonDetail(nextUpSeasonId),
    queryFn: async () => assertOk(await client.shows.seasons.getById.get(nextUpSeasonId)),
    enabled: nextUpSeasonId.length > 0,
    ...SESSION_SCOPED,
  });

  const savePosition = useMutation({
    mutationFn: async ({ positionSeconds, durationSeconds }: { positionSeconds: number; durationSeconds: number }) => {
      await client.playback.items.playback_state.put(activeItemId, {
        position_seconds: positionSeconds,
        duration_seconds: durationSeconds,
      });
    },
  });

  return {
    item,
    itemLoading,
    technicalInfo,
    technicalInfoError,
    refetchTechnicalInfo,
    hlsSession,
    hlsLoading,
    hlsError,
    refetchHls,
    subtitleTracks,
    trickplay,
    markers,
    chapters,
    nextUp,
    nextUpFetched,
    nextUpDurationMinutes,
    playbackState,
    playbackStateLoading,
    season,
    nextUpSeason,
    savePosition,
  };
}
