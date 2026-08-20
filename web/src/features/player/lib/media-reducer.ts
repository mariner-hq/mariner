import type { Dispatch } from "react";

/**
 * The player's media state — everything driven by <video>/hls.js events and
 * the transport/volume actions. One reducer makes the transitions explicit
 * and keeps the fragmentary setters out of the hook parameters: the video
 * events, attach and action hooks all dispatch against a single stable
 * function instead of carrying nine setter props (ADR-033).
 */
export interface MediaState {
  playing: boolean;
  /** Content-time position (media time + session start). */
  position: number;
  /** Content-time total (probed duration) — never the growing window. */
  duration: number;
  /** Content-time buffered edge (media buffered end + session start). */
  buffered: number;
  volume: number;
  muted: boolean;
  isFullscreen: boolean;
  buffering: boolean;
  videoError: string | null;
  /** True while the master playlist is being polled into existence (the
   *  server transcodes lazily; a slow software transcode takes seconds). */
  preparingStream: boolean;
}

export const INITIAL_MEDIA: MediaState = {
  playing: false,
  position: 0,
  duration: 0,
  buffered: 0,
  volume: 70,
  muted: false,
  isFullscreen: false,
  buffering: true,
  videoError: null,
  preparingStream: false,
};

export type MediaAction =
  | { type: "play" }
  | { type: "pause" }
  | { type: "ended" }
  | { type: "position"; position: number }
  | { type: "duration"; duration: number }
  | { type: "buffered"; buffered: number }
  | { type: "waiting" }
  /** canplay / playing / seeked — the element can render frames again. */
  | { type: "ready" }
  /** Explicit volume + muted pair (setVolume, changeVolume, volumechange). */
  | { type: "volume"; volume: number; muted: boolean }
  | { type: "toggleMute" }
  | { type: "fullscreen"; isFullscreen: boolean }
  /** Media/hls failure — the overlay replaces the spinner. */
  | { type: "error"; message: string }
  /** Retry — clear the error and go back to buffering. */
  | { type: "dismissError" }
  | { type: "preparing"; preparing: boolean }
  /** Per-item reset (navigating between items keeps the provider instance).
   *  Volume/mute/fullscreen survive — they're browser-level preferences. */
  | { type: "reset" };

export function mediaReducer(state: MediaState, action: MediaAction): MediaState {
  switch (action.type) {
    case "play":
      return { ...state, playing: true };
    case "pause":
      return { ...state, playing: false };
    case "ended":
      return { ...state, playing: false };
    case "position":
      return { ...state, position: action.position };
    case "duration":
      return { ...state, duration: action.duration };
    case "buffered":
      return { ...state, buffered: action.buffered };
    case "waiting":
      return { ...state, buffering: true };
    case "ready":
      return { ...state, buffering: false };
    case "volume":
      return { ...state, volume: action.volume, muted: action.muted };
    case "toggleMute":
      return { ...state, muted: !state.muted };
    case "fullscreen":
      return { ...state, isFullscreen: action.isFullscreen };
    case "error":
      return { ...state, videoError: action.message, buffering: false };
    case "dismissError":
      return { ...state, videoError: null, buffering: true };
    case "preparing":
      return { ...state, preparingStream: action.preparing };
    case "reset":
      return {
        ...state,
        playing: false,
        position: 0,
        duration: 0,
        buffered: 0,
        buffering: true,
        videoError: null,
        preparingStream: false,
      };
  }
}

export type MediaDispatch = Dispatch<MediaAction>;
