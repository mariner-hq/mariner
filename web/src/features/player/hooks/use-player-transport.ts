import { useCallback } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import {
  FINAL_SLACK_S,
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

  /**
   * Shared seek core. `exact = false` is the scrub/arrow-key path: native
   * seeks tolerate the +`SEEK_EDGE_SLACK_S` band past the buffered edge (a
   * small forward nudge may wait a beat for the next segment). `exact = true`
   * is the skip-intro/credits path (MAR-045, v1 retest 2026-09-03): the seek
   * must land AT the marker end in one click, so nothing beyond the actually
   * appended bytes is left to hls.js's live-window snapping — any target past
   * the buffered edge restarts the session anchored there (media 0 == target,
   * the mid-episode-resume mechanism — deterministic and exact).
   */
  const seekTo = useCallback(
    (contentSeconds: number, exact: boolean) => {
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
        // Growing: within the downloaded bytes seeks natively (the remux
        // outpaces playback 50–200×, so the buffer is almost always ahead);
        // beyond them — or before the window start — the session re-anchors:
        // the attach effect re-runs on startSeconds change and the server
        // cancels the old job and starts one at the new anchor (WI-5 v2
        // contract: the seek bar is disabled during growth, so this is the
        // keyboard/API escape hatch).
        const bufferedEnd =
          video.buffered.length > 0 ? video.buffered.end(video.buffered.length - 1) : 0;
        const reAnchor = (anchor: number) => {
          autoPlayRef.current = playingRef.current;
          pendingSeekRef.current = 0; // the new anchored file starts at media 0 ≈ target
          dispatch({ type: "position", position: target });
          setStartSeconds(anchor);
        };
        if (exact) {
          // Skip semantics: only a target inside already-downloaded bytes
          // seeks natively (exact there); everything else re-anchors — the
          // remux never waits on its own growth for a skip.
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

      // HLS: a segment only exists once the transcoder has produced it AND
      // the client has buffered it. Native `currentTime` is exact INSIDE
      // buffered data only; beyond it, hls.js (live-window mode — no ENDLIST
      // until the transcode finishes) snaps to whatever fragment exists, which
      // is what made skip clicks land short in batches (v1 retest 2026-09-03):
      // each click pushed forward by the one new segment the transcoder had
      // emitted since the last click, until the window was finally passed.
      const bufferedEnd =
        video && video.buffered.length > 0 ? video.buffered.end(video.buffered.length - 1) : 0;
      // The scrub path (below) never re-anchors inside the content's final
      // slack (a session starting within ~1 GOP/segment of the end used to
      // stall at loading — v1 retest 2026-09-02): it native-seeks to the
      // buffered edge and plays out to `ended`. The EXACT path re-anchors
      // there instead — see below.
      const inFinalSlack = total > 0 && target >= total - FINAL_SLACK_S;
      const reAnchor = (anchor: number) => {
        autoPlayRef.current = playingRef.current;
        endSessionRef.current();
        dispatch({ type: "position", position: target });
        setStartSeconds(anchor);
      };

      if (exact) {
        // Deterministic skip: inside the appended bytes → native (exact).
        // Before the window start, or past the buffered edge → restart the
        // session AT the target (media 0 == target — exact regardless of the
        // transcode state). That includes targets inside the final slack:
        // clamping those to the buffered edge made a credits-to-file-end skip
        // land at the transcode frontier instead of the end (v1 retest
        // 2026-09-03), and a re-anchored tail session is servable — ffmpeg's
        // hls muxer emits the trailing segment(s) + ENDLIST even 0.5 s from
        // EOF, so the stream plays out and `ended` fires.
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

      // Scrub/arrow-key path (committed semantics): a native seek is exact
      // inside buffered data, and a target within the slack band past the
      // buffered edge may wait a beat for the next segment; only targets
      // beyond that (or before the window start, or inside the final slack)
      // re-anchor / play out.
      if (!inFinalSlack && (target < start || mediaTarget > bufferedEnd + SEEK_EDGE_SLACK_S)) {
        reAnchor(target);
        return;
      }

      if (!video) return;
      const seekToTime =
        inFinalSlack && bufferedEnd > 0 ? Math.min(mediaTarget, bufferedEnd) : mediaTarget;
      try {
        video.currentTime = Math.max(0, seekToTime);
      } catch {
        // Setting currentTime before metadata loads is a no-op in some engines.
      }
    },
    [videoRef, liveRef, modeRef, endSessionRef, autoPlayRef, playingRef, pendingSeekRef, finalizedRef, dispatch, setStartSeconds],
  );

  /** Scrubbing / replay / forward — a nudge within the slack band may wait a
   *  beat for the next segment instead of restarting the session. */
  const seek = useCallback((contentSeconds: number) => seekTo(contentSeconds, false), [seekTo]);
  /** The skip-intro/credits seek (MAR-045): deterministic — lands AT the
   *  marker end in one click (native inside buffered data, exact session
   *  re-anchor beyond it, final-slack targets play out from the buffered
   *  edge). Never exposed to the scrub bar. */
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
      // With no probed total yet, don't clamp (the window grows); with one,
      // keep the target inside the movie.
      const target = total > 0 ? Math.max(0, Math.min(total, current + delta)) : Math.max(0, current + delta);
      seek(target);
    },
    [seek, videoRef, liveRef],
  );

  const replay = useCallback(() => seekBy(-10), [seekBy]);
  const forward = useCallback(() => seekBy(10), [seekBy]);

  return { togglePlay, seek, seekExact, seekBy, replay, forward, toggleFullscreen };
}
