import { useCallback } from "react";
import type { RefObject } from "react";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";

interface VolumeParams {
  videoRef: RefObject<HTMLVideoElement | null>;
  volumeRef: RefObject<number>;
  dispatch: MediaDispatch;
}

/**
 * Volume actions — explicit set, keyboard delta and mute toggle. State is
 * mirrored on the element (which fires volumechange back into the events
 * hook, so the reducer stays the single source of truth) and in the ref for
 * the once-bound handlers.
 */
export function usePlayerVolume({ videoRef, volumeRef, dispatch }: VolumeParams) {
  const setVolume = useCallback(
    (value: number) => {
      volumeRef.current = value;
      const video = videoRef.current;
      if (video) {
        video.volume = value / 100;
        video.muted = false;
      }
      dispatch({ type: "volume", volume: value, muted: false });
    },
    [videoRef, volumeRef, dispatch],
  );

  const toggleMute = useCallback(() => {
    const video = videoRef.current;
    if (video) video.muted = !video.muted;
    dispatch({ type: "toggleMute" });
  }, [videoRef, dispatch]);

  const changeVolume = useCallback(
    (delta: number) => {
      const next = Math.max(0, Math.min(100, volumeRef.current + delta));
      volumeRef.current = next;
      const video = videoRef.current;
      if (video) {
        video.volume = next / 100;
        video.muted = false;
      }
      dispatch({ type: "volume", volume: next, muted: false });
    },
    [videoRef, volumeRef, dispatch],
  );

  return { setVolume, toggleMute, changeVolume };
}
