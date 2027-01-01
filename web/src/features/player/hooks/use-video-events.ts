import { useEffect, useRef } from "react";
import type { RefObject } from "react";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import type { PositionSample } from "@/features/player/lib/playback-writer";
import { attemptPlay } from "@/features/player/lib/player-utils";
import type { LiveState } from "@/features/player/lib/player-utils";
import type { PlaybackMode } from "@/features/player/lib/direct-play";
import { PARTY_SEEK_LAND_BAND_SECONDS } from "@/features/party/lib/party-constants";
import { strings } from "@/lib/strings";

interface VideoEventsParams {
  recoveryTarget?: RefObject<number | null>;
  videoRef: RefObject<HTMLVideoElement | null>;
  /** Only dep that changes with the item — re-wires the listeners per item. */
  activeItemId: string;
  /** Identity-stable (the provider's `savePosition.mutate`), so it never re-wires. */
  persistPosition: (vars: PositionSample) => void;
  /** Party mode makes the server the single writer; the ended save is suppressed. */
  persistPositionEnabled: boolean;
  onPlaybackStart?: () => void;
  onNativeError?: () => boolean;
  dispatch: MediaDispatch;
  volumeRef: RefObject<number>;
  mutedRef: RefObject<boolean>;
  positionRef: RefObject<number>;
  liveRef: RefObject<LiveState>;
  totalDurationRef: RefObject<number>;
  modeRef: RefObject<PlaybackMode>;
  pendingSeekRef: RefObject<number | null>;
  autoPlayRef: RefObject<boolean>;
  setNextUpVisible: (value: boolean) => void;
  /** Runs once when playback ends with no next episode; the provider owns the
   *  profile `on_finish` routing. */
  onFinished: () => void;
  /** Party-mode optimistic seek hold: while set, the published position stays at
   *  the held target until the element lands there or the hold expires. */
  seekHoldRef: RefObject<number | null>;
  seekHoldUntilRef: RefObject<number>;
}

/**
 * Binds the <video> element's media events to the media state machine; the element
 * mounts per item so the effect re-runs per item. Volume/mute are read from refs at
 * bind time so changing the slider never re-wires the listeners.
 */
export function useVideoEvents({
  recoveryTarget,
  videoRef,
  activeItemId,
  persistPosition,
  persistPositionEnabled,
  onPlaybackStart,
  onNativeError,
  dispatch,
  volumeRef,
  mutedRef,
  positionRef,
  liveRef,
  totalDurationRef,
  modeRef,
  pendingSeekRef,
  autoPlayRef,
  setNextUpVisible,
  onFinished,
  seekHoldRef,
  seekHoldUntilRef,
}: VideoEventsParams) {
  // Latest-value ref (assigned during render, like the provider) so a preference
  // change never re-wires the media listeners.
  const onFinishedRef = useRef(onFinished);
  onFinishedRef.current = onFinished;

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;

    video.volume = volumeRef.current / 100;
    video.muted = mutedRef.current;

    const onPlay = () => {
      if (persistPositionEnabled) onPlaybackStart?.();
      dispatch({ type: "play" });
    };
    const onPause = () => {
      if (recoveryTarget?.current != null && (modeRef.current === "hls" || pendingSeekRef.current !== null)) return;
      dispatch({ type: "pause" });
    };
    const onTimeUpdate = () => {
      if (recoveryTarget?.current != null) return;
      positionRef.current = video.currentTime;
      const contentPosition = video.currentTime + liveRef.current.startSeconds;
      const hold = seekHoldRef.current;
      if (hold != null && Math.abs(contentPosition - hold) > PARTY_SEEK_LAND_BAND_SECONDS) {
        // A party far-seek is in flight: the server is re-minting the new window and
        // the element hasn't moved, so keep the scrubber at the click target instead
        // of letting the old playhead drag it back.
        if (performance.now() < seekHoldUntilRef.current) {
          dispatch({ type: "position", position: hold });
          return;
        }
        // The hold expired without landing — resume live tracking.
        seekHoldRef.current = null;
      } else if (hold != null) {
        seekHoldRef.current = null;
      }
      dispatch({ type: "position", position: contentPosition });
    };
    const onDurationChange = () => {
      const d = video.duration;
      if (Number.isFinite(d) && d > 0) {
        liveRef.current.mediaWindowEnd = d;
        // No probed total (direct play, or an unprobed item) → the element's duration wins.
        if (totalDurationRef.current <= 0) {
          totalDurationRef.current = liveRef.current.startSeconds + d;
          dispatch({ type: "duration", duration: totalDurationRef.current });
        }
      }
    };
    const onProgress = () => {
      if (video.buffered.length > 0) {
        dispatch({
          type: "buffered",
          buffered: video.buffered.end(video.buffered.length - 1) + liveRef.current.startSeconds,
        });
      }
    };
    const onWaiting = () => dispatch({ type: "waiting" });
    const onSeeked = () => dispatch({ type: "ready" });
    const onCanPlay = () => {
      dispatch({ type: "ready" });
      // Direct play/remux apply the resume position once metadata is here (HLS
      // already starts at the right place), then start playback.
      if (modeRef.current === "direct" || modeRef.current === "remux") {
        if (pendingSeekRef.current != null) {
          video.currentTime = pendingSeekRef.current;
          positionRef.current = pendingSeekRef.current;
          if (recoveryTarget) recoveryTarget.current = null;
          pendingSeekRef.current = null;
        }
        if (autoPlayRef.current) {
          // canplay repeats after seeks and stalls. Consume this source's start
          // request even if play() rejects; only a new gesture should retry it.
          autoPlayRef.current = false;
          void attemptPlay(video)?.catch(() => {
            // Autoplay blocked (or not ready yet) — the play button stays visible.
          });
        }
      }
    };
    const onPlaying = () => dispatch({ type: "ready" });
    const onVolumeChange = () => {
      dispatch({ type: "volume", volume: Math.round(video.volume * 100), muted: video.muted });
    };
    const onEnded = () => {
      if (recoveryTarget?.current != null) return;
      dispatch({ type: "ended" });
      // Save the end position so the server marks the item completed.
      const total = totalDurationRef.current;
      if (persistPositionEnabled && total > 0) {
        persistPosition({
          naturalEnd: true,
          positionSeconds: total,
          durationSeconds: total,
        });
      }
      setNextUpVisible(Boolean(liveRef.current.nextUp));
      // Only finish once the up-next lookup has settled — `nextUp === null` mid-flight
      // is not "no next episode".
      if (liveRef.current.nextUpFetched && !liveRef.current.nextUp) onFinishedRef.current();
    };
    const onError = () => {
      if (!onNativeError?.()) dispatch({ type: "error", message: strings.player.streamError });
    };

    video.addEventListener("play", onPlay);
    video.addEventListener("pause", onPause);
    video.addEventListener("timeupdate", onTimeUpdate);
    video.addEventListener("durationchange", onDurationChange);
    video.addEventListener("progress", onProgress);
    video.addEventListener("waiting", onWaiting);
    video.addEventListener("seeked", onSeeked);
    video.addEventListener("canplay", onCanPlay);
    video.addEventListener("playing", onPlaying);
    video.addEventListener("volumechange", onVolumeChange);
    video.addEventListener("ended", onEnded);
    video.addEventListener("error", onError);

    return () => {
      video.removeEventListener("play", onPlay);
      video.removeEventListener("pause", onPause);
      video.removeEventListener("timeupdate", onTimeUpdate);
      video.removeEventListener("durationchange", onDurationChange);
      video.removeEventListener("progress", onProgress);
      video.removeEventListener("waiting", onWaiting);
      video.removeEventListener("seeked", onSeeked);
      video.removeEventListener("canplay", onCanPlay);
      video.removeEventListener("playing", onPlaying);
      video.removeEventListener("volumechange", onVolumeChange);
      video.removeEventListener("ended", onEnded);
      video.removeEventListener("error", onError);
    };
  }, [
    activeItemId,
    recoveryTarget,
    persistPosition,
    persistPositionEnabled,
    onPlaybackStart,
    onNativeError,
    dispatch,
    videoRef,
    volumeRef,
    mutedRef,
    positionRef,
    liveRef,
    totalDurationRef,
    modeRef,
    pendingSeekRef,
    autoPlayRef,
    setNextUpVisible,
    seekHoldRef,
    seekHoldUntilRef,
  ]);
}
