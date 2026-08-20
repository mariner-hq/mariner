import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { usePlayerTransport } from "@/features/player/hooks/use-player-transport";
import type { LiveState } from "@/features/player/lib/player-utils";

function setup(overrides: { mode?: "direct" | "hls" | null; mediaWindowEnd?: number } = {}) {
  const videoRef = { current: document.createElement("video") };
  const liveRef = {
    current: {
      itemId: "item-1",
      startSeconds: 0,
      totalDuration: 2_590,
      mediaWindowEnd: overrides.mediaWindowEnd ?? 600,
      nextUp: null,
    } as LiveState,
  };
  const modeRef = { current: overrides.mode ?? "hls" };
  const endSessionRef = { current: vi.fn() };
  const autoPlayRef = { current: false };
  const playingRef = { current: true };
  const setStartSeconds = vi.fn();
  const dispatch = vi.fn() as unknown as MediaDispatch;
  const view = renderHook(() =>
    usePlayerTransport({
      videoRef,
      stageRef: { current: null },
      liveRef,
      modeRef,
      endSessionRef,
      autoPlayRef,
      playingRef,
      setStartSeconds,
      dispatch,
    }),
  );
  return { view, videoRef, liveRef, modeRef, endSessionRef, autoPlayRef, playingRef, setStartSeconds, dispatch };
}

beforeEach(() => {
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
});

describe("usePlayerTransport", () => {
  it("togglePlay plays a paused element and pauses a playing one", () => {
    const { view, videoRef } = setup();
    const play = vi.spyOn(videoRef.current, "play").mockResolvedValue(undefined);
    const pause = vi.spyOn(videoRef.current, "pause").mockImplementation(() => {});
    const setPaused = (paused: boolean) =>
      Object.defineProperty(videoRef.current, "paused", { value: paused, configurable: true });

    setPaused(true);
    act(() => view.result.current.togglePlay());
    expect(play).toHaveBeenCalled();

    setPaused(false);
    act(() => view.result.current.togglePlay());
    expect(pause).toHaveBeenCalled();
  });

  it("seeks natively in direct mode", () => {
    const { view, videoRef, setStartSeconds } = setup({ mode: "direct" });
    act(() => view.result.current.seek(754));
    expect(videoRef.current.currentTime).toBe(754);
    expect(setStartSeconds).not.toHaveBeenCalled();
  });

  it("re-mints the session for a far seek past the transcoded edge", () => {
    const { view, setStartSeconds, dispatch, endSessionRef, autoPlayRef, playingRef } = setup();
    // Edge = start(0) + mediaWindowEnd(600); slack 30 → 700 is far.
    act(() => view.result.current.seek(2_000));
    expect(endSessionRef.current).toHaveBeenCalled();
    expect(setStartSeconds).toHaveBeenCalledWith(2_000);
    expect(dispatch).toHaveBeenCalledWith({ type: "position", position: 2_000 });
    expect(autoPlayRef.current).toBe(playingRef.current);
  });

  it("seeks within the transcoded window directly on the element", () => {
    const { view, videoRef, setStartSeconds } = setup();
    act(() => view.result.current.seek(300)); // within edge + slack
    expect(videoRef.current.currentTime).toBe(300);
    expect(setStartSeconds).not.toHaveBeenCalled();
  });

  it("seekBy clamps to the probed total and replays/forwards ±10s", () => {
    const { view, videoRef } = setup({ mode: "direct" });
    act(() => view.result.current.seekBy(2_600)); // beyond the 2_590 total
    expect(videoRef.current.currentTime).toBe(2_590);

    videoRef.current.currentTime = 100;
    act(() => view.result.current.replay());
    expect(videoRef.current.currentTime).toBe(90);
    act(() => view.result.current.forward());
    expect(videoRef.current.currentTime).toBe(100);
  });
});
