import { useCallback } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";

interface VolumeParams {
  videoRef: RefObject<HTMLVideoElement | null>;
  volumeRef: RefObject<number>;
  setVolumeState: Dispatch<SetStateAction<number>>;
  setMutedState: Dispatch<SetStateAction<boolean>>;
}

/**
 * Volume actions — explicit set, keyboard delta and mute toggle. State is
 * mirrored on the element (which fires volumechange back into the events
 * hook, so the reducer stays the single source of truth) and in the ref for
 * the once-bound handlers.
 */
export function usePlayerVolume({ videoRef, volumeRef, setVolumeState, setMutedState }: VolumeParams) {
  const setVolume = useCallback(
    (value: number) => {
      volumeRef.current = value;
      const video = videoRef.current;
      if (video) {
        video.volume = value / 100;
        video.muted = false;
      }
      setVolumeState(value);
      setMutedState(false);
    },
    [videoRef, volumeRef, setVolumeState, setMutedState],
  );

  const toggleMute = useCallback(() => {
    const video = videoRef.current;
    if (video) video.muted = !video.muted;
    setMutedState((prev) => !prev);
  }, [videoRef, setMutedState]);

  const changeVolume = useCallback(
    (delta: number) => {
      const next = Math.max(0, Math.min(100, volumeRef.current + delta));
      volumeRef.current = next;
      const video = videoRef.current;
      if (video) {
        video.volume = next / 100;
        video.muted = false;
      }
      setVolumeState(next);
      setMutedState(false);
    },
    [videoRef, volumeRef, setVolumeState, setMutedState],
  );

  return { setVolume, toggleMute, changeVolume };
}
