import { describe, expect, it, vi } from "vitest";

import { DEFAULT_SUBTITLE_STYLE } from "@/features/player/hooks/use-player";
import { attemptPlay, BASE_LIVE, isResumable, sanitizeSubtitleStyle } from "@/features/player/lib/player-utils";
import type { components } from "@/types/api";

type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];

function playbackState(overrides: Partial<PlaybackStateResponse> = {}): PlaybackStateResponse {
  return { completed: false, position_seconds: 120, ...overrides } as PlaybackStateResponse;
}

describe("attemptPlay", () => {
  it("returns the play promise when playback is allowed", () => {
    const promise = Promise.resolve();
    const video = { play: vi.fn(() => promise) } as unknown as HTMLVideoElement;
    expect(attemptPlay(video)).toBe(promise);
  });

  it("returns undefined when play() throws synchronously (autoplay blocked)", () => {
    const video = {
      play: vi.fn(() => {
        throw new Error("NotAllowedError");
      }),
    } as unknown as HTMLVideoElement;
    expect(attemptPlay(video)).toBeUndefined();
  });
});

describe("isResumable", () => {
  it("is true for an in-progress position", () => {
    expect(isResumable(playbackState())).toBe(true);
  });

  it("is false for null, completed rows and zero positions", () => {
    expect(isResumable(null)).toBe(false);
    expect(isResumable(playbackState({ completed: true }))).toBe(false);
    expect(isResumable(playbackState({ position_seconds: 0 }))).toBe(false);
  });
});

describe("sanitizeSubtitleStyle", () => {
  it("falls back to the default for non-objects", () => {
    expect(sanitizeSubtitleStyle(null)).toBe(DEFAULT_SUBTITLE_STYLE);
    expect(sanitizeSubtitleStyle("junk")).toBe(DEFAULT_SUBTITLE_STYLE);
  });

  it("passes valid values through", () => {
    expect(sanitizeSubtitleStyle({ size: "sm", color: "yellow", background: "none", position: "high" })).toEqual({
      size: "sm",
      color: "yellow",
      background: "none",
      position: "high",
    });
  });

  it("rejects unknown fields per-field instead of casting the whole value (ADR-057)", () => {
    expect(sanitizeSubtitleStyle({ size: "xl", color: "blue", background: "fancy", position: "top" })).toEqual(
      DEFAULT_SUBTITLE_STYLE,
    );
  });
});

describe("BASE_LIVE", () => {
  it("starts empty — no item, no window", () => {
    expect(BASE_LIVE).toEqual({ itemId: "", startSeconds: 0, totalDuration: 0, mediaWindowEnd: 0, nextUp: null });
  });
});
