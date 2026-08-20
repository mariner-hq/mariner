import { useCallback, useEffect } from "react";
import type { RefObject } from "react";
import type { QueryClient, UseMutationResult } from "@tanstack/react-query";

import { client } from "@/lib/client";
import { POSITION_SAVE_INTERVAL_MS } from "@/features/player/lib/player-constants";
import type { LiveState } from "@/features/player/lib/player-utils";
import { itemKeys } from "@/lib/query-keys";

interface PositionPersistenceParams {
  videoRef: RefObject<HTMLVideoElement | null>;
  liveRef: RefObject<LiveState>;
  positionRef: RefObject<number>;
  totalDurationRef: RefObject<number>;
  wasPlayingRef: RefObject<boolean>;
  unmountRef: RefObject<{ itemId: string; duration: number; startSeconds: number }>;
  /** The provider's playback-state mutation — its `mutate` is identity-stable. */
  savePosition: UseMutationResult<void, Error, { positionSeconds: number; durationSeconds: number }>;
  queryClient: QueryClient;
  /** True while an item is open (direct or HLS) — the pagehide save/end only fires then. */
  itemActive: boolean;
  endSession: () => void;
  playing: boolean;
}

/**
 * Position persistence: the 10s tick, the pause/ended save, the unmount save
 * (refresh/close) and the pagehide save+session-end. All values are read from
 * refs so the latest position and the correct content-time offset are used
 * even when the component unmounts mid-frame.
 */
export function usePositionPersistence({
  videoRef,
  liveRef,
  positionRef,
  totalDurationRef,
  wasPlayingRef,
  unmountRef,
  savePosition,
  queryClient,
  itemActive,
  endSession,
  playing,
}: PositionPersistenceParams) {
  /* ---- Save the current position immediately — used when the player
     closes (mini-player close, leaving the page without pausing) or the tab
     hides, so the resume point is never older than the last 10s tick. Also
     invalidates continue-watching so the home screen picks up the new
     position without a manual refresh. ---- */
  const persistNow = useCallback(() => {
    const { itemId, totalDuration, startSeconds } = liveRef.current;
    const pos = (videoRef.current?.currentTime ?? positionRef.current) + startSeconds;
    if (itemId.length > 0 && pos > 0 && totalDuration > 0) {
      void client.playback.items.playback_state
        .put(
          itemId,
          { position_seconds: pos, duration_seconds: totalDuration },
          { keepalive: true },
        )
        .catch(() => {
          // Position lost for this session — acceptable for v1.
        });
    }
    void queryClient.invalidateQueries({ queryKey: itemKeys.continueWatching });
  }, [queryClient, liveRef, positionRef, videoRef]);

  /* ---- Persist + end the session on pagehide (refresh / tab close). Fires
     for BOTH playback modes: React cleanup does not run on tab close, so a
     direct-mode tab drop would lose its final position without this listener
     (the 10s tick is the only other save). `endSession` is a no-op in direct
     mode (no HLS session exists). ---- */
  useEffect(() => {
    if (!itemActive) return;
    const onPageHide = () => {
      persistNow();
      endSession();
    };
    window.addEventListener("pagehide", onPageHide);
    return () => window.removeEventListener("pagehide", onPageHide);
  }, [itemActive, endSession, persistNow]);

  /* ---- Persist position every 10s while playing. ---- */
  useEffect(() => {
    if (!playing || totalDurationRef.current <= 0) return;
    const interval = setInterval(() => {
      savePosition.mutate({
        positionSeconds: positionRef.current + liveRef.current.startSeconds,
        durationSeconds: totalDurationRef.current,
      });
    }, POSITION_SAVE_INTERVAL_MS);
    return () => clearInterval(interval);
  }, [playing, savePosition, liveRef, positionRef, totalDurationRef]);

  /* ---- Persist on pause / ended (playing → paused transition only). ---- */
  useEffect(() => {
    if (
      wasPlayingRef.current &&
      !playing &&
      positionRef.current + liveRef.current.startSeconds > 0 &&
      totalDurationRef.current > 0
    ) {
      savePosition.mutate({
        positionSeconds: positionRef.current + liveRef.current.startSeconds,
        durationSeconds: totalDurationRef.current,
      });
    }
    wasPlayingRef.current = playing;
  }, [playing, savePosition, liveRef, positionRef, totalDurationRef, wasPlayingRef]);

  /* ---- Persist on real unmount (refresh/close — fire-and-forget, cleanup
     can't await). Values are read from refs so the latest position and the
     correct content-time offset are used. ---- */
  useEffect(() => {
    const video = videoRef.current;
    // Copy the ref OBJECTS (not their values): the cleanup must read the
    // latest position/duration at unmount — capturing the values here would
    // freeze them at mount time.
    const unmount = unmountRef;
    const position = positionRef;
    return () => {
      const { itemId: id, duration: dur, startSeconds: start } = unmount.current;
      const pos = (video?.currentTime ?? position.current) + start;
      if (pos > 0 && dur > 0) {
        // keepalive: the browser cancels plain fetches during pagehide/close;
        // without it the final position delta is dropped on refresh.
        void client.playback.items.playback_state
          .put(id, { position_seconds: pos, duration_seconds: dur }, { keepalive: true })
          .catch(() => {
            // Position lost for this session — acceptable for v1.
          });
      }
    };
  }, [videoRef, positionRef, unmountRef]);

  return { persistNow };
}
