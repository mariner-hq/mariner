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
  setStartSeconds: Dispatch<SetStateAction<number | null>>;
  dispatch: MediaDispatch;
}

/**
 * Transport actions (play/pause, seek, fullscreen) over the <video> element and
 * the HLS session lifecycle; state is read through refs so callbacks stay stable.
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
      const mediaTarget = target - start;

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
          // Finalized: the whole anchored file is seekable over Range.
          try {
            video.currentTime = Math.max(0, mediaTarget);
          } catch {
            // Pre-metadata seek — nothing to do.
          }
          return;
        }
        // Growing: within the downloaded bytes seeks natively (the remux
        // outpaces playback, so the buffer is almost always ahead); beyond them
        // — or before the window start — the session re-anchors at the target.
        const bufferedEnd =
          video.buffered.length > 0 ? video.buffered.end(video.buffered.length - 1) : 0;
        const reAnchor = (anchor: number) => {
          autoPlayRef.current = playingRef.current;
          pendingSeekRef.current = 0; // the new anchored file starts at media 0 ≈ target
          dispatch({ type: "position", position: target });
          setStartSeconds(anchor);
        };
        if (exact) {
          // Skip semantics: only a target inside downloaded bytes seeks natively;
          // everything else re-anchors — a skip never waits on remux growth.
          if (mediaTarget >= 0 && mediaTarget <= bufferedEnd) {
            try {
              video.currentTime = mediaTarget;
            } catch {
              // Pre-metadata seek — nothing to do.
            }
            return;
          }
          reAnchor(target);
          return;
        }
        if (mediaTarget < 0 || mediaTarget > bufferedEnd + SEEK_EDGE_SLACK_S) {
          reAnchor(target);
          return;
        }
        try {
          video.currentTime = Math.max(0, mediaTarget);
        } catch {
          // Pre-metadata seek — nothing to do.
        }
        return;
      }

      // HLS: a segment exists only once the transcoder produced it AND the
      // client buffered it. A native seek is exact inside buffered data only;
      // beyond it hls.js (live-window mode, no ENDLIST until the transcode
      // finishes) snaps to whatever fragment exists.
      const bufferedEnd =
        video && video.buffered.length > 0 ? video.buffered.end(video.buffered.length - 1) : 0;
      // Re-anchors leave at least `HLS_END_RUNWAY_S` of content after the anchor
      // so the new session still has something to encode; mid-file targets are
      // untouched, so this only bites for skips aimed at the final second.
      const reAnchor = (anchor: number) => {
        autoPlayRef.current = playingRef.current;
        endSessionRef.current();
        dispatch({ type: "position", position: target });
        const capped = total > 0 ? Math.min(anchor, Math.max(0, total - HLS_END_RUNWAY_S)) : anchor;
        setStartSeconds(capped);
      };

      if (exact) {
        // Deterministic skip: inside the appended bytes → native (exact); past
        // the edge → restart the session AT the target (media 0 == target).
        if (target < start) {
          reAnchor(target);
          return;
        }
        if (mediaTarget <= bufferedEnd) {
          if (!video) return;
          try {
            video.currentTime = Math.max(0, mediaTarget);
          } catch {
            // Setting currentTime before metadata loads is a no-op in some engines.
          }
          return;
        }
        reAnchor(target);
        return;
      }

      // Scrub/arrow-key path: native seeks are exact inside buffered data; only
      // targets past the slack band (or before the window) re-anchor.
      if (target < start || mediaTarget > bufferedEnd + SEEK_EDGE_SLACK_S) {
        reAnchor(target);
        return;
      }

      if (!video) return;
      try {
        video.currentTime = Math.max(0, mediaTarget);
      } catch {
        // Setting currentTime before metadata loads is a no-op in some engines.
      }
    },
    [videoRef, liveRef, modeRef, endSessionRef, autoPlayRef, playingRef, pendingSeekRef, finalizedRef, dispatch, setStartSeconds],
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
      const current = (video?.currentTime ?? 0) + start;
      // With no probed total yet the window grows, so don't clamp; otherwise stay inside the movie.
      const target = total > 0 ? Math.max(0, Math.min(total, current + delta)) : Math.max(0, current + delta);
      seek(target);
    },
    [seek, videoRef, liveRef],
  );

  const replay = useCallback(() => seekBy(-10), [seekBy]);
  const forward = useCallback(() => seekBy(10), [seekBy]);

  return { togglePlay, seek, seekExact, seekBy, replay, forward, toggleFullscreen };
}
