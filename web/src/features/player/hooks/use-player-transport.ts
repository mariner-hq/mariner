import { useCallback } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { SEEK_EDGE_SLACK_S } from "@/features/player/lib/player-constants";
import { attemptPlay } from "@/features/player/lib/player-utils";
import type { LiveState } from "@/features/player/lib/player-utils";
import type { PlaybackMode } from "@/features/player/lib/direct-play";

interface TransportParams {
  videoRef: RefObject<HTMLVideoElement | null>;
  stageRef: RefObject<HTMLDivElement | null>;
  liveRef: RefObject<LiveState>;
  modeRef: RefObject<PlaybackMode>;
  endSessionRef: RefObject<() => void>;
  autoPlayRef: RefObject<boolean>;
  playingRef: RefObject<boolean>;
  /** Resume/finalize/re-anchor seek to apply once the next stream is ready. */
  pendingSeekRef: RefObject<number | null>;
  /** True once the growing remux became finalized (WI-5 v2) — native seeks. */
  finalizedRef: RefObject<boolean>;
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
  pendingSeekRef,
  finalizedRef,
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
      const { startSeconds: start, totalDuration: total } = liveRef.current;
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

      if (modeRef.current === "remux") {
        if (!video) return;
        if (finalizedRef.current) {
          // Finalized (WI-5 v2): the whole anchored file is seekable over
          // Range — native seek, like direct play.
          try {
            video.currentTime = Math.max(0, mediaTarget);
          } catch {
            // Pre-metadata seek — nothing to do.
          }
          return;
        }
        // Growing: within the buffered region seeks natively (the remux
        // outpaces playback 50–200×, so the buffer is almost always ahead);
        // beyond it — or before the window start — the session re-anchors:
        // the attach effect re-runs on startSeconds change and the server
        // cancels the old job and starts one at the new anchor (WI-5 v2
        // contract: the seek bar is disabled during growth, so this is the
        // keyboard/API escape hatch).
        const bufferedEnd =
          video.buffered.length > 0 ? video.buffered.end(video.buffered.length - 1) : 0;
        if (mediaTarget < 0 || mediaTarget > bufferedEnd + SEEK_EDGE_SLACK_S) {
          autoPlayRef.current = playingRef.current;
          pendingSeekRef.current = 0; // the new anchored file starts at media 0 ≈ target
          dispatch({ type: "position", position: target });
          setStartSeconds(target);
          return;
        }
        try {
          video.currentTime = Math.max(0, mediaTarget);
        } catch {
          // Pre-metadata seek — nothing to do.
        }
        return;
      }

      // HLS: a segment only exists once the transcoder has produced it AND
      // the client has buffered it. A native `currentTime` seek is exact
      // inside buffered data, but into not-yet-available territory hls.js
      // (live-window mode) snaps to whatever fragment exists — the skip-
      // click-into-an-unloaded-segment bug (v1 feedback 2026-09-02) that
      // landed AFTER the target. Restart the session anchored at the target
      // instead: the server fast-forwards the transcode there, media 0 ==
      // target, and the seek is exact — the same mechanism as a mid-episode
      // resume. `target < start` (before the window) re-anchors for the same
      // reason.
      const bufferedEnd =
        video && video.buffered.length > 0 ? video.buffered.end(video.buffered.length - 1) : 0;
      // …but NOT into the final slack of the content: a session re-anchored
      // at the last seconds has nothing left to transcode, so it never emits
      // a segment and the player stalls at loading (v1 retest 2026-09-02).
      // Finish in place instead — native-seek (clamped to the buffered edge)
      // and let the stream play out to `ended`.
      const nearContentEnd = total > 0 && target >= total - SEEK_EDGE_SLACK_S;
      if (!nearContentEnd && (target < start || mediaTarget > bufferedEnd + SEEK_EDGE_SLACK_S)) {
        autoPlayRef.current = playingRef.current;
        endSessionRef.current();
        dispatch({ type: "position", position: target });
        setStartSeconds(target);
        return;
      }

      if (!video) return;
      const seekTo =
        nearContentEnd && bufferedEnd > 0 ? Math.min(mediaTarget, bufferedEnd) : mediaTarget;
      try {
        video.currentTime = Math.max(0, seekTo);
      } catch {
        // Setting currentTime before metadata loads is a no-op in some engines.
      }
    },
    [videoRef, liveRef, modeRef, endSessionRef, autoPlayRef, playingRef, pendingSeekRef, finalizedRef, dispatch, setStartSeconds],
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
