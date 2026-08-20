import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { usePlayerVolume } from "@/hooks/use-player-volume";

function setup() {
  const videoRef = { current: document.createElement("video") };
  const volumeRef = { current: 70 };
  const setVolumeState = vi.fn();
  const setMutedState = vi.fn();
  const view = renderHook(() =>
    usePlayerVolume({ videoRef, volumeRef, setVolumeState, setMutedState }),
  );
  return { view, videoRef, volumeRef, setVolumeState, setMutedState };
}

beforeEach(() => {
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
});

describe("usePlayerVolume", () => {
  it("setVolume mirrors the value on the element, the ref and the state, and unmutes", () => {
    const { view, videoRef, volumeRef, setVolumeState, setMutedState } = setup();
    act(() => view.result.current.setVolume(35));
    expect(volumeRef.current).toBe(35);
    expect(videoRef.current.volume).toBeCloseTo(0.35);
    expect(videoRef.current.muted).toBe(false);
    expect(setVolumeState).toHaveBeenCalledWith(35);
    expect(setMutedState).toHaveBeenCalledWith(false);
  });

  it("changeVolume applies a clamped delta from the ref", () => {
    const { view, videoRef, volumeRef, setVolumeState } = setup();
    act(() => view.result.current.changeVolume(20));
    expect(volumeRef.current).toBe(90);
    expect(videoRef.current.volume).toBeCloseTo(0.9);
    expect(setVolumeState).toHaveBeenCalledWith(90);

    act(() => view.result.current.changeVolume(50)); // 90 + 50 → clamp at 100
    expect(volumeRef.current).toBe(100);
    expect(setVolumeState).toHaveBeenCalledWith(100);
  });

  it("toggleMute flips the element and the state from the previous value", () => {
    const { view, videoRef, setMutedState } = setup();
    act(() => view.result.current.toggleMute());
    expect(videoRef.current.muted).toBe(true);
    const update = setMutedState.mock.calls[0]?.[0];
    expect(update(false)).toBe(true);
    expect(update(true)).toBe(false);
  });
});
