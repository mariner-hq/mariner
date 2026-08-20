import { useEffect } from "react";
import type { RefObject } from "react";

import { attemptPlay } from "@/lib/player-utils";
import type { LiveState } from "@/lib/player-utils";
import { strings } from "@/lib/strings";

interface VideoEventsParams {
  videoRef: RefObject<HTMLVideoElement | null>;
  /** Only dep that changes with the item — re-wires the listeners per item. */
  activeItemId: string;
  /** Identity-stable mutation fn (the provider's `savePosition.mutate`). */
  persistPosition: (vars: { positionSeconds: number; durationSeconds: number }) => void;
  volumeRef: RefObject<number>;
  mutedRef: RefObject<boolean>;
  positionRef: RefObject<number>;
  liveRef: RefObject<LiveState>;
  totalDurationRef: RefObject<number>;
  modeRef: RefObject<"direct" | "hls" | null>;
  pendingSeekRef: RefObject<number | null>;
  autoPlayRef: RefObject<boolean>;
  setPlaying: (value: boolean) => void;
  setPosition: (value: number) => void;
  setDuration: (value: number) => void;
  setBuffered: (value: number) => void;
  setBuffering: (value: boolean) => void;
  setVolumeState: (value: number) => void;
  setMutedState: (value: boolean) => void;
  setNextUpVisible: (value: boolean) => void;
  setVideoError: (value: string | null) => void;
}

/**
 * Binds the <video> element's media events to the provider's playback state.
 * The element only exists while an item is active (it mounts with the stage),
 * so the effect re-runs per item; the handlers read values they need from
 * refs so they stay fresh. The volume/mute the element starts with are read
 * from refs (synced each render) so changing the volume slider never re-wires
 * the listeners.
 */
export function useVideoEvents({
  videoRef,
  activeItemId,
  persistPosition,
  volumeRef,
  mutedRef,
  positionRef,
  liveRef,
  totalDurationRef,
  modeRef,
  pendingSeekRef,
  autoPlayRef,
  setPlaying,
  setPosition,
  setDuration,
  setBuffered,
  setBuffering,
  setVolumeState,
  setMutedState,
  setNextUpVisible,
  setVideoError,
}: VideoEventsParams) {
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;

    video.volume = volumeRef.current / 100;
    video.muted = mutedRef.current;

    const onPlay = () => setPlaying(true);
    const onPause = () => setPlaying(false);
    const onTimeUpdate = () => {
      positionRef.current = video.currentTime;
      setPosition(video.currentTime + liveRef.current.startSeconds);
    };
    const onDurationChange = () => {
      const d = video.duration;
      if (Number.isFinite(d) && d > 0) {
        liveRef.current.mediaWindowEnd = d;
        // No probed total (direct play, or an unprobed item) → the real
        // duration comes from the element itself.
        if (totalDurationRef.current <= 0) {
          totalDurationRef.current = d;
          setDuration(liveRef.current.startSeconds + d);
        }
      }
    };
    const onProgress = () => {
      if (video.buffered.length > 0) {
        setBuffered(video.buffered.end(video.buffered.length - 1) + liveRef.current.startSeconds);
      }
    };
    const onWaiting = () => setBuffering(true);
    const onSeeked = () => setBuffering(false);
    const onCanPlay = () => {
      setBuffering(false);
      // Direct play: apply the resume position once metadata is here (HLS
      // sessions already start at the right place) and start playback.
      if (modeRef.current === "direct") {
        if (pendingSeekRef.current != null) {
          video.currentTime = pendingSeekRef.current;
          pendingSeekRef.current = null;
        }
        if (autoPlayRef.current) {
          void attemptPlay(video)?.catch(() => {
            // Autoplay blocked (or not ready yet) — the play button stays visible.
          });
        }
      }
    };
    const onPlaying = () => setBuffering(false);
    const onVolumeChange = () => {
      setVolumeState(Math.round(video.volume * 100));
      setMutedState(video.muted);
    };
    const onEnded = () => {
      setPlaying(false);
      // Save the end position so the server marks the item completed.
      const total = totalDurationRef.current;
      if (total > 0) {
        persistPosition({
          positionSeconds: video.currentTime + liveRef.current.startSeconds || total,
          durationSeconds: total,
        });
      }
      setNextUpVisible(Boolean(liveRef.current.nextUp));
    };
    const onError = () => {
      setVideoError(strings.player.streamError);
      setBuffering(false);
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
    persistPosition,
    videoRef,
    volumeRef,
    mutedRef,
    positionRef,
    liveRef,
    totalDurationRef,
    modeRef,
    pendingSeekRef,
    autoPlayRef,
    setPlaying,
    setPosition,
    setDuration,
    setBuffered,
    setBuffering,
    setVolumeState,
    setMutedState,
    setNextUpVisible,
    setVideoError,
  ]);
}
