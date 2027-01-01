import { useCallback } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import {
  HLS_END_RUNWAY_S,
  SEEK_EDGE_SLACK_S,
} from "@/features/player/lib/player-constants";
import { attemptPlay } from "@/features/player/lib/player-utils";
import type { LiveState } from "@/features/player/lib/player-utils";
import type { PlaybackMode } from "@/features/player/lib/direct-play";

interface TransportParams {
  recoveryTarget?: RefObject<number | null>;
  seekFailedSource?: (target: number) => boolean;
  videoRef: RefObject<HTMLVideoElement | null>;
  stageRef: RefObject<HTMLDivElement | null>;
  liveRef: RefObject<LiveState>;
  modeRef: RefObject<PlaybackMode>;
  endSessionRef: RefObject<() => void>;
  autoPlayRef: RefObject<boolean>;
  playingRef: RefObject<boolean>;
  /** Resume/finalize/re-anchor seek to apply once the next stream is ready. */
  pendingSeekRef: RefObject<number | null>;
  /** True once the growing remux finalized — the whole file is seekable. */
  finalizedRef: RefObject<boolean>;
  setRemuxFinalized: (finalized: boolean) => void;
  restart: (playing: boolean) => void;
  setStartSeconds: Dispatch<SetStateAction<number | null>>;
  dispatch: MediaDispatch;
}

/**
 * Transport actions (play/pause, seek, fullscreen) over the <video> element and
 * the HLS session lifecycle; state is read through refs so callbacks stay stable.
 */
export function usePlayerTransport({
  recoveryTarget,
  seekFailedSource,
  videoRef,
  stageRef,
  liveRef,
  modeRef,
  endSessionRef,
  autoPlayRef,
  playingRef,
  pendingSeekRef,
  finalizedRef,
  setRemuxFinalized,
  restart,
  setStartSeconds,
  dispatch,
}: TransportParams) {
  const togglePlay = useCallback(() => {
    const video = videoRef.current;
    if (!video) return;
    if (video.paused) {
      void attemptPlay(video)?.catch(() => {});
    } else {
      // A user pause supersedes a pending start, even before first readiness.
      // A pause event from unloading a replaced source must not do that.
      autoPlayRef.current = false;
      try {
        video.pause();
      } catch {
        // jsdom's media element has no pause() implementation.
      }
    }
  }, [videoRef, autoPlayRef]);

  /**
   * Shared seek core. `exact = false` (scrub/arrow keys) tolerates a small band
   * past the buffered edge; `exact = true` (skip intro/credits) must land AT the
   * target in one click, so anything beyond the appended bytes re-anchors the
   * session there (media 0 == target).
   */
  const seekTo = useCallback(
    (contentSeconds: number, exact: boolean) => {
      const video = videoRef.current;
      const { startSeconds: start, totalDuration: total } = liveRef.current;
      const target = Math.max(0, Math.min(contentSeconds, total || contentSeconds));
      if (seekFailedSource?.(target)) {
        if (contentSeconds === 0) restart(playingRef.current);
        return;
      }
      const mediaTarget = target - start;

      const mode = modeRef.current;
      if (!mode || (!video && mode !== "hls")) return;
      if ((mode === "hls" || mode === "remux") && recoveryTarget?.current != null) {
        recoveryTarget.current = target;
        dispatch({ type: "position", position: target });
        setStartSeconds(target);
        if (contentSeconds === 0) restart(playingRef.current);
        return;
      }
      // Range serving extends a finalized remux to the end of the item,
      // never backwards before its anchor. Growing remux and HLS share
      // the same buffered-edge rule; exact chapter skips get no slack.
      const range = mode === "direct" || (mode === "remux" && finalizedRef.current);
      const bufferedEnd = video?.buffered.length ? video.buffered.end(video.buffered.length - 1) : 0;
      const inWindow = mediaTarget >= 0 && (range || mediaTarget <= bufferedEnd + (exact ? 0 : SEEK_EDGE_SLACK_S));
      if (inWindow || mode === "direct") {
        if (!video) return;
        try {
          video.currentTime = Math.max(0, mediaTarget);
        } catch {
          return; // A rejected pre-metadata seek is not a replay.
        }
      } else {
        autoPlayRef.current = playingRef.current;
        dispatch({ type: "position", position: target });
        if (mode === "remux") {
          pendingSeekRef.current = 0;
          setRemuxFinalized(false);
          setStartSeconds(target);
        } else {
          endSessionRef.current();
          // Leave enough content for the encoder to produce a segment.
          setStartSeconds(total > 0 ? Math.min(target, Math.max(0, total - HLS_END_RUNWAY_S)) : target);
        }
      }
      if (contentSeconds === 0) restart(playingRef.current);
    },
    [videoRef, liveRef, modeRef, endSessionRef, autoPlayRef, playingRef, pendingSeekRef, finalizedRef, dispatch, setStartSeconds, setRemuxFinalized, restart, seekFailedSource, recoveryTarget],
  );

  const seek = useCallback((contentSeconds: number) => seekTo(contentSeconds, false), [seekTo]);
  /** Skip-intro/credits seek: exact in one click, never exposed to the scrub bar. */
  const seekExact = useCallback((contentSeconds: number) => seekTo(contentSeconds, true), [seekTo]);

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
      const current = recoveryTarget?.current ?? ((video?.currentTime ?? 0) + start);
      // With no probed total yet the window grows, so don't clamp; otherwise stay inside the movie.
      const target = total > 0 ? Math.max(0, Math.min(total, current + delta)) : Math.max(0, current + delta);
      seek(target);
    },
    [seek, videoRef, liveRef, recoveryTarget],
  );

  const replay = useCallback(() => seekBy(-10), [seekBy]);
  const forward = useCallback(() => seekBy(10), [seekBy]);

  return { togglePlay, seek, seekExact, seekBy, replay, forward, toggleFullscreen };
}
