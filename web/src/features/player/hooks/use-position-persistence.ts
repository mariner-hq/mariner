import { useCallback, useEffect, useLayoutEffect, useRef } from "react";
import type { RefObject } from "react";

import type { PositionSample } from "@/features/player/lib/playback-writer";
import { POSITION_SAVE_INTERVAL_MS } from "@/features/player/lib/player-constants";
import type { LiveState } from "@/features/player/lib/player-utils";

interface PositionPersistenceParams {
  recoveryTarget?: RefObject<number | null>;
  videoRef: RefObject<HTMLVideoElement | null>;
  liveRef: RefObject<LiveState>;
  positionRef: RefObject<number>;
  totalDurationRef: RefObject<number>;
  wasPlayingRef: RefObject<boolean>;
  unmountRef: RefObject<{ itemId: string; duration: number; startSeconds: number }>;
  savePosition: { mutate: (sample: PositionSample) => void };
  activeItemId: string;
  /** Party mode makes the server the single writer; no client saves fire. */
  enabled: boolean;
  endSession: () => void;
  playing: boolean;
}

/** Position persistence: the 10s tick, pause/ended, unmount and pagehide saves.
 *  Values come from refs so the latest position survives a mid-frame unmount. */
export function usePositionPersistence({
  recoveryTarget,
  videoRef,
  liveRef,
  positionRef,
  totalDurationRef,
  wasPlayingRef,
  unmountRef,
  savePosition,
  activeItemId,
  enabled,
  endSession,
  playing,
}: PositionPersistenceParams) {
  /* ---- Save immediately on close/tab-hide so the resume point is never older
     than the last 10s tick. The writer owns acknowledgement handling. ---- */
  const persistNow = useCallback(() => {
    if (!enabled) return;
    const { itemId, totalDuration, startSeconds } = liveRef.current;
    const pos = recoveryTarget?.current ?? ((videoRef.current?.currentTime ?? positionRef.current) + startSeconds);
    if (itemId.length > 0 && pos >= 0 && totalDuration > 0) {
      savePosition.mutate({ positionSeconds: pos, durationSeconds: totalDuration });
    }
  }, [enabled, liveRef, positionRef, videoRef, savePosition, recoveryTarget]);

  /* ---- Persist + end the session on pagehide. React cleanup does not run on
     tab close, so direct mode would lose its final position (`endSession` is a
     no-op there). ---- */
  useEffect(() => {
    if (!activeItemId || !enabled) return;
    const onPageHide = () => {
      persistNow();
      endSession();
    };
    window.addEventListener("pagehide", onPageHide);
    return () => window.removeEventListener("pagehide", onPageHide);
  }, [activeItemId, enabled, endSession, persistNow]);

  const lastWriter = useRef(savePosition);
  useLayoutEffect(() => { lastWriter.current = savePosition; }, [savePosition]);

  // Duration may arrive after play without another render. Only a change
  // of item or playback lifecycle should restart the ten-second cadence.
  useEffect(() => {
    if (!activeItemId || !enabled || !playing) return;
    const interval = setInterval(() => {
      const duration = totalDurationRef.current;
      if (liveRef.current.itemId !== activeItemId || !Number.isFinite(duration) || duration <= 0) return;
      lastWriter.current.mutate({
        positionSeconds: recoveryTarget?.current ?? (positionRef.current + liveRef.current.startSeconds),
        durationSeconds: duration,
      });
    }, POSITION_SAVE_INTERVAL_MS);
    return () => clearInterval(interval);
  }, [activeItemId, enabled, playing, liveRef, positionRef, totalDurationRef, recoveryTarget]);

  /* ---- Persist on pause / ended. ---- */
  useEffect(() => {
    const position = recoveryTarget?.current ?? (positionRef.current + liveRef.current.startSeconds);
    if (
      enabled &&
      wasPlayingRef.current &&
      !playing &&
      position >= 0 &&
      totalDurationRef.current > 0
    ) {
      savePosition.mutate({
        positionSeconds: position,
        durationSeconds: totalDurationRef.current,
      });
    }
    wasPlayingRef.current = playing;
  }, [enabled, playing, savePosition, liveRef, positionRef, totalDurationRef, wasPlayingRef, recoveryTarget]);

  /* ---- Persist on real unmount — fire-and-forget, cleanup can't await. ---- */
  // Capture the final keepalive before passive cleanup retires the viewer's
  // outbox. Retirement prevents any later retry or invalidation.
  useLayoutEffect(() => {
    const video = videoRef.current;
    // Copy the ref objects, not their values: cleanup reads the latest position
    // at unmount.
    const unmount = unmountRef;
    const position = positionRef;
    const recovery = recoveryTarget;
    return () => {
      if (!enabled) return;
      const { itemId: id, duration: dur, startSeconds: start } = unmount.current;
      const pos = recovery?.current ?? ((video?.currentTime ?? position.current) + start);
      if (id && pos >= 0 && dur > 0) {
        lastWriter.current.mutate({ positionSeconds: pos, durationSeconds: dur });
      }
    };
  }, [enabled, videoRef, positionRef, unmountRef, recoveryTarget]);

  return { persistNow };
}
