import { useCallback, useEffect, useLayoutEffect, useMemo, useRef } from "react";
import { onlineManager, skipToken, useQuery, useQueryClient } from "@tanstack/react-query";

import { assertOk, isApiError } from "@/lib/api";
import { client } from "@/lib/client";
import { selectChapters } from "@/features/player/lib/chapters";
import { claimHlsReader } from "@/features/player/lib/hls-reader";
import type { PlaybackMode } from "@/features/player/lib/direct-play";
import { homeKeys, itemKeys, playerKeys } from "@/lib/query-keys";
import { playbackWriter } from "@/features/player/lib/playback-writer";
import { useToast } from "@/components/ui/use-toast";
import { strings } from "@/lib/strings";
import { useSeason, useTechnicalInfo } from "@/hooks/use-items";
import { useEpisodeNeighbour } from "@/features/player/hooks/use-episodes";
import type { components } from "@/types/api";

/** Per-item data fetches (session, subtitles, trickplay, up-next, playback state);
 *  split out so the provider owns the playback lifecycle, not the fetching. */

/** Session-scoped: the player owns its session state, and a tab-refocus refetch
 *  re-minted the HLS session and seeked playback back to the start. */
const SESSION_SCOPED = { refetchOnWindowFocus: false } as const;

export function useHlsSession(
  itemId: string,
  startSeconds: number | null,
  mode: PlaybackMode,
  /** Party mode mints nothing: the shared session comes from the room transport. */
  partyMode = false,
  /** Embedded bitmap subtitle track burned into this session, if any. */
  subtitleTrackId: string | null = null,
  /** Explicit HDR/10-bit request (default false = SDR tone-mapped). */
  hdr = false,
) {
  const release = useRef<() => void>(() => {});
  const endSession = useCallback(() => release.current(), []);
  const enabled = Boolean(itemId) && startSeconds !== null && mode === "hls" && !partyMode;
  useLayoutEffect(() => endSession, [endSession, enabled, itemId, startSeconds, subtitleTrackId, hdr]);
  const query = useQuery({
    queryKey: playerKeys.hls(itemId, startSeconds, subtitleTrackId, hdr),
    queryFn: startSeconds === null || partyMode ? skipToken : async ({ signal }) => {
      const reader = claimHlsReader();
      release.current = reader.release;
      // Cancel query delivery, but let the HTTP response supply the id
      // needed to detach a reader the server may already have registered.
      signal.addEventListener("abort", reader.release, { once: true });
      try {
        const session = assertOk(await client.streaming.items.hls.get(itemId, {
          playback_sync: true,
          start_seconds: startSeconds,
          client_session_id: reader.clientId,
          ...(subtitleTrackId ? { subtitle_track_id: subtitleTrackId } : {}),
          ...(hdr ? { hdr: true } : {}),
        }));
        reader.accept(session.session_id);
        return session;
      } catch (error) {
        reader.release();
        throw error;
      } finally {
        signal.removeEventListener("abort", reader.release);
      }
    },
    // Sessions expire server-side, so reopening the player must re-mint; run only
    // in HLS mode, once the playback mode has been decided.
    enabled,
    staleTime: 0,
    ...SESSION_SCOPED,
    // A 503 means another session holds the transcode slot (e.g. a tab at the cap)
    // and frees it when done, so wait it out rather than surfacing the failure
    // overlay. Never retry a denied request on the viewer's behalf.
    retry: (failureCount, error) => {
      if (isApiError(error)) {
        if (error.code === "unauthorized" || error.code === "forbidden") return false;
        if (error.code === "service_unavailable") return failureCount < 5;
      }
      return failureCount < 1;
    },
    retryDelay: (attempt) => 1_000 + attempt * 1_500,
  });
  return { query, endSession };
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
    // A 404 kicks off on-demand generation (~10s on hardware decode), so poll every
    // 5s for ~1 minute so the preview can appear during the first watch; per-item
    // dedup keeps the extra 404s cheap. Then give up quietly.
    staleTime: 5 * 60_000,
    retry: 12,
    retryDelay: 5_000,
    ...SESSION_SCOPED,
  });
}

/** Skip intro/credits markers for the current item; errors mean "no markers" and
 *  the pill hides. The server enqueues detection on first read, so while analysis
 *  is pending we poll every 5s for ~1 minute, then give up quietly. */
const MARKER_POLL_SECONDS = 5_000;
const MARKER_POLL_ATTEMPTS = 12;
// A wall-clock window, not an attempt counter, so a re-mount doesn't restart the clock.
const MARKER_POLL_WINDOW_MS = MARKER_POLL_SECONDS * MARKER_POLL_ATTEMPTS;

/** Item's poll-window start, so a long-lived session doesn't poll forever for a season
 *  that never resolves; resets when the item changes. */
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
      // Terminal (or a failed fetch) never opens the clock or schedules another poll.
      if (status !== "absent" && status !== "pending") return false;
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
  return useEpisodeNeighbour(itemId, "next", enabled);
}

let launchSequence = 0;
const inactive = { begin: () => {}, mutate: () => {}, restart: () => {}, resume: () => {} };
const MAX_PENDING_ITEMS = 16;
class OutstandingSaves extends Error {}

/** Owned by the keyed viewer provider, not the route or query cache. A full
 * outbox applies backpressure to discovery rather than evicting an ambiguous PUT. */
function viewerOutbox(viewerId: string) {
  const writers = new Map<string, ReturnType<typeof playbackWriter>>();
  let active: string | undefined;
  function release(item: string) {
    const writer = writers.get(item);
    if (writer && active !== item && !writer.outstanding()) {
      writer.retire();
      writers.delete(item);
    }
  }
  return {
    viewerId,
    attach(item: string, writer: ReturnType<typeof playbackWriter>) {
      active = item;
      writers.set(item, writer);
      return () => {
        active = undefined;
        release(item);
      };
    },
    release,
    async reconcile(item: string) {
      const previous = writers.get(item);
      if (previous) await previous.retry();
      else if (writers.size >= MAX_PENDING_ITEMS) {
        // A manual retry must also work if the browser never went offline.
        await Promise.all([...writers.values()].map((writer) => writer.retry()));
      }
      if (writers.has(item) || writers.size >= MAX_PENDING_ITEMS) {
        throw new OutstandingSaves();
      }
    },
    reconnect() {
      for (const writer of writers.values()) writer.reconnect();
    },
    retire() {
      for (const writer of writers.values()) writer.retire();
      writers.clear();
    },
  };
}

/** Generated types describe the contract; validate the wire before trusting
 * either an initial base or an acknowledgement to advance a live writer. */
function validSnapshot(
  value: components["schemas"]["PlaybackSyncResponse"],
  viewerId: string,
  itemId: string,
) {
  if (value.viewer_id !== viewerId || value.version !== 1 || value.transport_read_only !== true ||
      !Number.isSafeInteger(value.revision) || value.revision < 0) return false;
  const state = value.state;
  if (state === null) return true;
  return Boolean(state) && value.revision > 0 && state.media_item_id === itemId &&
    typeof state.completed === "boolean" && Number.isSafeInteger(state.updated_at) &&
    Number.isFinite(state.duration_seconds) && state.duration_seconds >= 0 &&
    state.duration_seconds <= 31_536_000 && Number.isFinite(state.position_seconds) &&
    state.position_seconds >= 0 && state.position_seconds <= state.duration_seconds;
}

async function discoverLaunch(itemId: string, viewerId: string) {
  const result = await client.playback.items.playback_sync.post(itemId);
  if (!result.data && result.response.status >= 500) throw new Error("Playback unavailable");
  const current = assertOk(result);
  if (!validSnapshot(current, viewerId, itemId) || current.outcome !== "current") {
    throw new RangeError("Unsupported playback sync response");
  }
  return current;
}

export function usePlaybackLaunch(itemId: string, viewerId: string) {
  const cache = useQueryClient();
  const toast = useToast();
  const outbox = useMemo(() => viewerOutbox(viewerId), [viewerId]);
  useEffect(() => {
    window.addEventListener("online", outbox.reconnect);
    return () => {
      window.removeEventListener("online", outbox.reconnect);
      outbox.retire();
    };
  }, [outbox]);
  const key = useMemo(() => playerKeys.playbackLaunch(itemId, viewerId, ++launchSequence), [itemId, viewerId]);
  const query = useQuery({
    queryKey: key,
    enabled: Boolean(itemId),
    staleTime: "static",
    // Registration orders starts across devices. A lost response must not
    // turn a reconnect or focus event into a later start.
    // Run the offline check immediately instead of queuing the first POST.
    networkMode: "always",
    retry: false,
    retryOnMount: false,
    refetchOnReconnect: false,
    refetchOnWindowFocus: false,
    queryFn: async ({ signal }) => {
      if (!onlineManager.isOnline() || !navigator.onLine) throw new Error("Playback unavailable");
      await outbox.reconcile(itemId);
      signal.throwIfAborted();
      return discoverLaunch(itemId, viewerId);
    },
  });
  const initial = query.data;
  const writer = useMemo(() => {
    if (!initial) return;
    return playbackWriter(initial, async (body) => {
      const result = await client.playback.items.playback_sync.put(itemId, { ...body, expected_viewer: outbox.viewerId }, { keepalive: true });
      if (result.response.status >= 500 || [408, 429].includes(result.response.status)) throw new Error("Playback unavailable");
      return result.response.ok && result.data && validSnapshot(result.data, viewerId, itemId) ? result.data : undefined;
    }, () => {
      void cache.invalidateQueries({ queryKey: itemKeys.continueWatching });
      void cache.invalidateQueries({ queryKey: homeKeys.feed });
    }, {
      overflow: () => toast.show(strings.player.syncOverflow),
      failed: () => toast.show(strings.player.syncFailed),
      settled: () => outbox.release(itemId),
    });
  }, [cache, initial, itemId, outbox, toast, viewerId]);
  useEffect(() => {
    if (writer) return outbox.attach(itemId, writer);
  }, [itemId, outbox, writer]);
  const controls = useMemo(() => writer ? {
    ...writer,
    resume: () => writer.resume(() => discoverLaunch(itemId, viewerId)),
  } : inactive, [itemId, viewerId, writer]);
  return { query, writer: controls };
}

/** Every piece of server data the player needs; the provider owns the playback
 *  lifecycle, not the fetching. */
export function usePlayerData(
  activeItemId: string,
  viewerId: string,
  /** Party mode: the shared session drives attach, so up-next is disabled too
   *  (a party has no queue, so no member is offered a solo advance). */
  partyMode = false,
) {
  const { data: item, isLoading: itemLoading, isError: itemError, refetch: refetchItem } = useQuery({
    queryKey: itemKeys.detail(activeItemId),
    queryFn: async () => assertOk(await client.items.getById.get(activeItemId)),
    enabled: activeItemId.length > 0,
    ...SESSION_SCOPED,
  });
  const {
    data: technicalInfo,
    isError: technicalInfoError,
  } = useTechnicalInfo(activeItemId, { pollWhilePending: true });
  const { data: subtitleTracks } = useSubtitleTracks(activeItemId);
  const { data: trickplay } = useTrickplayManifest(activeItemId);
  const { data: markers } = useMarkers(activeItemId);
  const chapters = useMemo(() => selectChapters(markers ?? null), [markers]);
  const nextQuery = useNextUp(activeItemId, !partyMode);
  const nextUp = partyMode || nextQuery.isError ? null : nextQuery.data;
  const nextUpFetched = nextQuery.isFetched;
  // The up-next card's runtime comes from the probe, not the metadata value.
  const { data: nextUpTechnical } = useTechnicalInfo(nextUp?.id ?? "");
  const nextUpDurationMinutes =
    nextUpTechnical?.summary?.duration_seconds != null
      ? Math.round(nextUpTechnical.summary.duration_seconds / 60)
      : undefined;
  // Party mode never offers the resume dialog (the shared session decides the window).
  const { query: launch, writer: savePosition } = usePlaybackLaunch(partyMode ? "" : activeItemId, viewerId);

  // The item response carries season_id, never the number — one cached fetch.
  const { data: season } = useSeason(item?.season_id ?? "", SESSION_SCOPED);
  const { data: nextUpSeason } = useSeason(nextUp?.season_id ?? "", SESSION_SCOPED);

  return {
    item,
    itemLoading,
    itemError: itemError || launch.isError,
    savesOutstanding: launch.error instanceof OutstandingSaves,
    refetchItem: launch.isError ? launch.refetch : refetchItem,
    technicalInfo,
    technicalInfoError,
    subtitleTracks,
    trickplay,
    markers,
    chapters,
    nextUp,
    nextUpFetched,
    nextUpDurationMinutes,
    playbackState: launch.data?.state,
    playbackStateLoading: !partyMode && !launch.data,
    playbackRevision: launch.data?.revision,
    season,
    nextUpSeason,
    savePosition,
  };
}
