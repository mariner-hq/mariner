import { describe, expect, it } from "vitest";

import { INITIAL_MEDIA, mediaReducer } from "@/features/player/lib/media-reducer";

describe("mediaReducer", () => {
  it("tracks play state from element events", () => {
    expect(mediaReducer(INITIAL_MEDIA, { type: "play" }).playing).toBe(true);
    expect(mediaReducer(mediaReducer(INITIAL_MEDIA, { type: "play" }), { type: "pause" }).playing).toBe(false);
    expect(mediaReducer({ ...INITIAL_MEDIA, playing: true }, { type: "ended" }).playing).toBe(false);
  });

  it("tracks content-time position, duration and buffered edge", () => {
    const positioned = mediaReducer(INITIAL_MEDIA, { type: "position", position: 754 });
    expect(positioned.position).toBe(754);
    expect(mediaReducer(positioned, { type: "duration", duration: 2_590 }).duration).toBe(2_590);
    expect(mediaReducer(INITIAL_MEDIA, { type: "buffered", buffered: 1_000 }).buffered).toBe(1_000);
  });

  it("flips buffering on waiting vs ready", () => {
    expect(mediaReducer(INITIAL_MEDIA, { type: "waiting" }).buffering).toBe(true);
    expect(mediaReducer({ ...INITIAL_MEDIA, buffering: true }, { type: "ready" }).buffering).toBe(false);
  });

  it("applies explicit volume+mute pairs and toggles mute", () => {
    const muted = mediaReducer(INITIAL_MEDIA, { type: "volume", volume: 35, muted: true });
    expect(muted).toMatchObject({ volume: 35, muted: true });
    expect(mediaReducer(muted, { type: "toggleMute" }).muted).toBe(false);
  });

  it("tracks fullscreen from the fullscreenchange listener", () => {
    expect(mediaReducer(INITIAL_MEDIA, { type: "fullscreen", isFullscreen: true }).isFullscreen).toBe(true);
  });

  it("an error replaces the spinner; retry clears it back to buffering", () => {
    const errored = mediaReducer(INITIAL_MEDIA, { type: "error", message: "stream failed" });
    expect(errored).toMatchObject({ videoError: "stream failed", buffering: false });
    expect(mediaReducer(errored, { type: "dismissError" })).toMatchObject({
      videoError: null,
      buffering: true,
    });
  });

  it("tracks the manifest warm-up poll", () => {
    expect(mediaReducer(INITIAL_MEDIA, { type: "preparing", preparing: true }).preparingStream).toBe(true);
  });

  it("reset zeroes the item-bound fields but keeps browser-level preferences", () => {
    const playing = mediaReducer(INITIAL_MEDIA, { type: "play" });
    const dirty = mediaReducer(playing, { type: "position", position: 800 });
    const withPrefs = mediaReducer(dirty, { type: "volume", volume: 35, muted: true });
    const reset = mediaReducer(withPrefs, { type: "reset" });

    expect(reset).toMatchObject({
      playing: false,
      position: 0,
      duration: 0,
      buffered: 0,
      buffering: true,
      videoError: null,
      preparingStream: false,
    });
    expect(reset.volume).toBe(35); // browser preference survives
    expect(reset.muted).toBe(true);
  });
});
