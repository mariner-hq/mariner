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
  /** The playback-state mutation — its `mutate` is identity-stable. */
  savePosition: UseMutationResult<void, Error, { positionSeconds: number; durationSeconds: number }>;
  queryClient: QueryClient;
  /** True while an item is open — the pagehide save/end only fires then. */
  itemActive: boolean;
  /** Party mode makes the server the single writer; no client saves fire. */
  enabled: boolean;
  endSession: () => void;
  playing: boolean;
}

/** Position persistence: the 10s tick, pause/ended, unmount and pagehide saves.
 *  Values come from refs so the latest position survives a mid-frame unmount. */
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
  enabled,
  endSession,
  playing,
}: PositionPersistenceParams) {
  /* ---- Save immediately on close/tab-hide so the resume point is never older
     than the last 10s tick; also invalidates continue-watching. ---- */
  const persistNow = useCallback(() => {
    if (!enabled) return;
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
          // Position lost for this session — acceptable.
        });
    }
    void queryClient.invalidateQueries({ queryKey: itemKeys.continueWatching });
  }, [enabled, queryClient, liveRef, positionRef, videoRef]);

  /* ---- Persist + end the session on pagehide. React cleanup does not run on
     tab close, so direct mode would lose its final position (`endSession` is a
     no-op there). ---- */
  useEffect(() => {
    if (!itemActive || !enabled) return;
    const onPageHide = () => {
      persistNow();
      endSession();
    };
    window.addEventListener("pagehide", onPageHide);
    return () => window.removeEventListener("pagehide", onPageHide);
  }, [itemActive, enabled, endSession, persistNow]);

  useEffect(() => {
    if (!enabled || !playing || totalDurationRef.current <= 0) return;
    const interval = setInterval(() => {
      savePosition.mutate({
        positionSeconds: positionRef.current + liveRef.current.startSeconds,
        durationSeconds: totalDurationRef.current,
      });
    }, POSITION_SAVE_INTERVAL_MS);
    return () => clearInterval(interval);
  }, [enabled, playing, savePosition, liveRef, positionRef, totalDurationRef]);

  /* ---- Persist on pause / ended. ---- */
  useEffect(() => {
    if (
      enabled &&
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
  }, [enabled, playing, savePosition, liveRef, positionRef, totalDurationRef, wasPlayingRef]);

  /* ---- Persist on real unmount — fire-and-forget, cleanup can't await. ---- */
  useEffect(() => {
    const video = videoRef.current;
    // Copy the ref objects, not their values: cleanup reads the latest position
    // at unmount.
    const unmount = unmountRef;
    const position = positionRef;
    return () => {
      if (!enabled) return;
      const { itemId: id, duration: dur, startSeconds: start } = unmount.current;
      const pos = (video?.currentTime ?? position.current) + start;
      if (pos > 0 && dur > 0) {
        // keepalive: the browser cancels plain fetches on pagehide/close.
        void client.playback.items.playback_state
          .put(id, { position_seconds: pos, duration_seconds: dur }, { keepalive: true })
          .catch(() => {
            // Position lost for this session — acceptable.
          });
      }
    };
  }, [enabled, videoRef, positionRef, unmountRef]);

  return { persistNow };
}
