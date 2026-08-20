import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { usePlayerVolume } from "@/features/player/hooks/use-player-volume";

function setup() {
  const videoRef = { current: document.createElement("video") };
  const volumeRef = { current: 70 };
  const dispatch = vi.fn() as unknown as MediaDispatch;
  const view = renderHook(() => usePlayerVolume({ videoRef, volumeRef, dispatch }));
  return { view, videoRef, volumeRef, dispatch };
}

beforeEach(() => {
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
});

describe("usePlayerVolume", () => {
  it("setVolume mirrors the value on the element and the ref, and unmutes via dispatch", () => {
    const { view, videoRef, volumeRef, dispatch } = setup();
    act(() => view.result.current.setVolume(35));
    expect(volumeRef.current).toBe(35);
    expect(videoRef.current.volume).toBeCloseTo(0.35);
    expect(videoRef.current.muted).toBe(false);
    expect(dispatch).toHaveBeenCalledWith({ type: "volume", volume: 35, muted: false });
  });

  it("changeVolume applies a clamped delta from the ref", () => {
    const { view, videoRef, volumeRef, dispatch } = setup();
    act(() => view.result.current.changeVolume(20));
    expect(volumeRef.current).toBe(90);
    expect(videoRef.current.volume).toBeCloseTo(0.9);
    expect(dispatch).toHaveBeenCalledWith({ type: "volume", volume: 90, muted: false });

    act(() => view.result.current.changeVolume(50)); // 90 + 50 → clamp at 100
    expect(volumeRef.current).toBe(100);
    expect(dispatch).toHaveBeenCalledWith({ type: "volume", volume: 100, muted: false });
  });

  it("toggleMute flips the element and dispatches the toggle", () => {
    const { view, videoRef, dispatch } = setup();
    act(() => view.result.current.toggleMute());
    expect(videoRef.current.muted).toBe(true);
    expect(dispatch).toHaveBeenCalledWith({ type: "toggleMute" });
  });
});
