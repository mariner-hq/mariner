import { useCallback } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { SEEK_EDGE_SLACK_S } from "@/features/player/lib/player-constants";
import { attemptPlay } from "@/features/player/lib/player-utils";
import type { LiveState } from "@/features/player/lib/player-utils";

interface TransportParams {
  videoRef: RefObject<HTMLVideoElement | null>;
  stageRef: RefObject<HTMLDivElement | null>;
  liveRef: RefObject<LiveState>;
  modeRef: RefObject<"direct" | "hls" | null>;
  endSessionRef: RefObject<() => void>;
  autoPlayRef: RefObject<boolean>;
  playingRef: RefObject<boolean>;
  setStartSeconds: Dispatch<SetStateAction<number | null>>;
  dispatch: MediaDispatch;
}

/**
 * Transport actions — play/pause, seeking and fullscreen, all wrapping the
 * <video> element and the HLS session lifecycle. Reads state through refs so
 * the callbacks stay stable (ADR-033).
 */
export function usePlayerTransport({
  videoRef,
  stageRef,
  liveRef,
  modeRef,
  endSessionRef,
  autoPlayRef,
  playingRef,
  setStartSeconds,
  dispatch,
}: TransportParams) {
  const togglePlay = useCallback(() => {
    const video = videoRef.current;
    if (!video) return;
    if (video.paused) {
      void attemptPlay(video)?.catch(() => {});
    } else {
      try {
        video.pause();
      } catch {
        // jsdom's media element has no pause() implementation.
      }
    }
  }, [videoRef]);

  const seek = useCallback(
    (contentSeconds: number) => {
      const video = videoRef.current;
      const { startSeconds: start, totalDuration: total, mediaWindowEnd } = liveRef.current;
      const target = Math.max(0, Math.min(contentSeconds, total || contentSeconds));
      const mediaTarget = target - start;

      // Direct play seeks natively — the whole file is on the server.
      if (modeRef.current === "direct") {
        if (!video) return;
        try {
          video.currentTime = Math.max(0, mediaTarget);
        } catch {
          // Pre-metadata seek — nothing to do.
        }
        return;
      }

      // HLS: the segment isn't available yet when the target is before the
      // session window (the transcode never emitted those segments) or far
      // past the transcoded edge. Restart the session at the target so the
      // server fast-forwards the transcode there — the cheap, correct way to
      // seek anywhere in a lazily-transcoded stream.
      const edge = start + mediaWindowEnd;
      if (target < start || mediaTarget > edge + SEEK_EDGE_SLACK_S) {
        autoPlayRef.current = playingRef.current;
        endSessionRef.current();
        dispatch({ type: "position", position: target });
        setStartSeconds(target);
        return;
      }

      if (!video) return;
      try {
        video.currentTime = Math.max(0, mediaTarget);
      } catch {
        // Setting currentTime before metadata loads is a no-op in some engines.
      }
    },
    [videoRef, liveRef, modeRef, endSessionRef, autoPlayRef, playingRef, dispatch, setStartSeconds],
  );

  const toggleFullscreen = useCallback(() => {
    const element = stageRef.current;
    if (!element) return;
    if (document.fullscreenElement) {
      void document.exitFullscreen().catch(() => {});
    } else {
      void element.requestFullscreen().catch(() => {});
    }
  }, [stageRef]);

  const seekBy = useCallback(
    (delta: number) => {
      const video = videoRef.current;
      const { startSeconds: start, totalDuration: total } = liveRef.current;
      const current = (video?.currentTime ?? 0) + start;
      // With no probed total yet, don't clamp (the window grows); with one,
      // keep the target inside the movie.
      const target = total > 0 ? Math.max(0, Math.min(total, current + delta)) : Math.max(0, current + delta);
      seek(target);
    },
    [seek, videoRef, liveRef],
  );

  const replay = useCallback(() => seekBy(-10), [seekBy]);
  const forward = useCallback(() => seekBy(10), [seekBy]);

  return { togglePlay, seek, seekBy, replay, forward, toggleFullscreen };
}
