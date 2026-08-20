import { useQuery } from "@tanstack/react-query";

import { assertOk, isApiError } from "@/lib/api";
import { client } from "@/lib/client";
import { clientSessionId } from "@/lib/client-session";
import { playerKeys } from "@/lib/query-keys";

/* ------------------------------------------------------------------ */
/*  Player data-fetching hooks                                         */
/* ------------------------------------------------------------------ */

/** The player's per-item data fetches — session minting, subtitle tracks,
 *  trickplay manifests, up-next and playback state. Split out of the provider
 *  (ADR-033: one concern per module) so the provider owns the playback
 *  lifecycle, not the fetching. */

export function useHlsSession(
  itemId: string,
  startSeconds: number | null,
  mode: "direct" | "hls" | null,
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
    enabled: itemId.length > 0 && startSeconds !== null && mode === "hls",
    staleTime: 0,
    // A session is a LIVE server resource: refocusing the tab must NOT
    // re-mint it. The default refetchOnWindowFocus would fetch a new session
    // on every return to the tab, re-attaching the video at the session start
    // and seeking playback back to the resume/seek target.
    refetchOnWindowFocus: false,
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
  });
}

export function useTrickplayManifest(itemId: string) {
  return useQuery({
    queryKey: playerKeys.trickplay(itemId),
    queryFn: async () => assertOk(await client.items.trickplay.get(itemId)),
    enabled: itemId.length > 0,
    // A 404 kicks off on-demand generation server-side — retry once, then give
    // up quietly (the seek preview simply hides; it's never an error state).
    staleTime: 5 * 60_000,
    retry: 1,
  });
}

export function useNextUp(itemId: string) {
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
    enabled: itemId.length > 0,
    staleTime: 60_000,
  });
}

export function usePlaybackState(itemId: string) {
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
    enabled: itemId.length > 0,
    staleTime: 0,
  });
}
