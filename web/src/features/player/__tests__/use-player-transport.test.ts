import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { usePlayerTransport } from "@/features/player/hooks/use-player-transport";
import type { LiveState } from "@/features/player/lib/player-utils";

function setup(overrides: { mode?: "direct" | "hls" | "remux" | null; mediaWindowEnd?: number; finalized?: boolean } = {}) {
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
  const pendingSeekRef = { current: null as number | null };
  const finalizedRef = { current: overrides.finalized ?? false };
  const setStartSeconds = vi.fn();
  const restart = vi.fn();
  const setRemuxFinalized = vi.fn();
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
      pendingSeekRef,
      finalizedRef,
      setRemuxFinalized,
      restart,
      setStartSeconds,
      dispatch,
    }),
  );
  return { view, videoRef, liveRef, modeRef, endSessionRef, autoPlayRef, playingRef, pendingSeekRef, finalizedRef, setStartSeconds, dispatch, restart, setRemuxFinalized };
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

  it("re-mints the session for a far seek past the buffered edge", () => {
    const { view, setStartSeconds, dispatch, endSessionRef, autoPlayRef, playingRef } = setup();
    // No buffered data yet → any forward seek past the 30 s slack re-anchors
    // the session at the target (media 0 == target → exact position).
    act(() => view.result.current.seek(2_000));
    expect(endSessionRef.current).toHaveBeenCalled();
    expect(setStartSeconds).toHaveBeenCalledWith(2_000);
    expect(dispatch).toHaveBeenCalledWith({ type: "position", position: 2_000 });
    expect(autoPlayRef.current).toBe(playingRef.current);
  });

  it("re-anchors an HLS seek into not-yet-loaded segments (skip-click bug)", () => {
    const { view, videoRef, setStartSeconds } = setup();
    // The transcoder has only produced [0, 120]. A skip to 2000 must NOT rely
    // on hls.js waiting for the segment (it snaps to the existing fragment,
    // landing short) — the session restarts at the target instead.
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 120,
      },
      configurable: true,
    });
    act(() => view.result.current.seek(2_000));
    expect(setStartSeconds).toHaveBeenCalledWith(2_000);
    expect(videoRef.current.currentTime).toBe(0);
  });

  it("seeks within the buffered HLS window directly on the element", () => {
    const { view, videoRef, setStartSeconds } = setup();
    // Fully buffered window [0, 600] — a native seek is exact here.
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 600,
      },
      configurable: true,
    });
    act(() => view.result.current.seek(300));
    expect(videoRef.current.currentTime).toBe(300);
    expect(setStartSeconds).not.toHaveBeenCalled();
  });

  it("seeks natively in finalized remux mode", () => {
    const { view, videoRef, setStartSeconds } = setup({ mode: "remux", finalized: true });
    act(() => view.result.current.seek(754));
    expect(videoRef.current.currentTime).toBe(754);
    expect(setStartSeconds).not.toHaveBeenCalled();
  });

  it("only starts replay after an accepted origin seek", () => {
    const { view, videoRef, liveRef, restart, setStartSeconds, setRemuxFinalized } = setup({ mode: "remux", finalized: true });
    Object.defineProperty(videoRef.current, "currentTime", { set: () => { throw new Error("no metadata"); } });
    act(() => view.result.current.seekExact(0));
    expect(restart).not.toHaveBeenCalled();
    liveRef.current.startSeconds = 754;
    act(() => view.result.current.seek(0));
    expect(setRemuxFinalized).toHaveBeenCalledWith(false);
    expect(setStartSeconds).toHaveBeenCalledWith(0);
    expect(restart).toHaveBeenCalledOnce();
    expect(setStartSeconds).toHaveBeenCalledBefore(restart);
  });

  it("re-anchors a growing remux for a seek beyond the buffered edge (WI-5 v2)", () => {
    const { view, videoRef, setStartSeconds, dispatch, autoPlayRef, playingRef, pendingSeekRef } = setup({
      mode: "remux",
      finalized: false,
    });
    // No buffered data → any forward seek past the slack re-anchors.
    act(() => view.result.current.seek(2_000));
    expect(setStartSeconds).toHaveBeenCalledWith(2_000);
    expect(pendingSeekRef.current).toBe(0); // the new anchored file starts at media 0 ≈ target
    expect(dispatch).toHaveBeenCalledWith({ type: "position", position: 2_000 });
    expect(autoPlayRef.current).toBe(playingRef.current);
    expect(videoRef.current.currentTime).toBe(0);
  });

  it("re-anchors a growing remux for a seek before the window start", () => {
    const { view, videoRef, liveRef, setStartSeconds } = setup({ mode: "remux", finalized: false });
    liveRef.current.startSeconds = 100;
    videoRef.current.currentTime = 50; // content 150, media 50
    act(() => view.result.current.seek(50)); // content 50 < window start 100
    expect(setStartSeconds).toHaveBeenCalledWith(50);
  });

  it("seeks a growing remux within the buffered region natively", () => {
    const { view, videoRef, setStartSeconds } = setup({ mode: "remux", finalized: false });
    // Simulate a buffered region [0, 120] in media time.
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 120,
      },
      configurable: true,
    });
    act(() => view.result.current.seek(100)); // media 100 ≤ 120 + slack
    expect(videoRef.current.currentTime).toBe(100);
    expect(setStartSeconds).not.toHaveBeenCalled();
  });

  it("re-anchors a seek into the content's final seconds at end − 1 (tail sessions are servable)", () => {
    const { view, videoRef, setStartSeconds, endSessionRef } = setup();
    // The transcoder has buffered [0, 2550] of a 2590 s item. A scrub/skip to
    // the last seconds re-anchors at `end − HLS_END_RUNWAY_S` (2589) — tail
    // sessions are servable, so this does not stall.
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 2550,
      },
      configurable: true,
    });
    act(() => view.result.current.seek(2_589.5)); // within the last seconds of the 2590 end
    expect(endSessionRef.current).toHaveBeenCalled();
    expect(setStartSeconds).toHaveBeenCalledWith(2_589); // capped at end − 1
  });

  it("seeks exactly when the near-end target is already buffered", () => {
    const { view, videoRef, setStartSeconds } = setup();
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 2590,
      },
      configurable: true,
    });
    act(() => view.result.current.seek(2_589));
    expect(videoRef.current.currentTime).toBe(2_589);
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

  /* ---- seekExact — the deterministic skip-intro/credits seek. Unlike the
     scrub-bar seek it tolerates NO slack past the buffered edge: hls.js would
     snap to the fragment that exists (the click-pushes-forward bug), so the
     session re-anchors at the target instead. ---- */

  it("seekExact re-anchors a skip target just past the buffered edge (no slack band)", () => {
    const { view, videoRef, setStartSeconds, endSessionRef, dispatch, autoPlayRef, playingRef } = setup();
    // The scrub-bar seek tolerates this 20 s gap (inside the +30 s slack);
    // the skip seek must not — hls.js snaps to the available edge.
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 120,
      },
      configurable: true,
    });
    act(() => view.result.current.seekExact(140));
    expect(endSessionRef.current).toHaveBeenCalled();
    expect(setStartSeconds).toHaveBeenCalledWith(140);
    expect(dispatch).toHaveBeenCalledWith({ type: "position", position: 140 });
    expect(autoPlayRef.current).toBe(playingRef.current);
  });

  it("seekExact lands natively when the skip target is already buffered", () => {
    const { view, videoRef, setStartSeconds } = setup();
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 600,
      },
      configurable: true,
    });
    act(() => view.result.current.seekExact(300));
    expect(videoRef.current.currentTime).toBe(300);
    expect(setStartSeconds).not.toHaveBeenCalled();
  });

  it("seekExact re-anchors a skip into the content's final seconds at end − 1", () => {
    const { view, videoRef, setStartSeconds, endSessionRef, dispatch } = setup();
    // Credits running to the file end: the skip target sits in the final
    // second. It re-anchors at `end − HLS_END_RUNWAY_S` (2589 of 2590) instead
    // of clamping to the buffered edge or stalling.
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 2550,
      },
      configurable: true,
    });
    act(() => view.result.current.seekExact(2_589.5));
    expect(endSessionRef.current).toHaveBeenCalled();
    expect(setStartSeconds).toHaveBeenCalledWith(2_589); // capped at end − 1
    expect(dispatch).toHaveBeenCalledWith({ type: "position", position: 2_589.5 });
  });

  it("seekExact seeks natively in direct mode", () => {
    const { view, videoRef, setStartSeconds } = setup({ mode: "direct" });
    act(() => view.result.current.seekExact(754));
    expect(videoRef.current.currentTime).toBe(754);
    expect(setStartSeconds).not.toHaveBeenCalled();
  });

  it("seekExact re-anchors a growing remux past its downloaded bytes", () => {
    const { view, videoRef, setStartSeconds, pendingSeekRef, dispatch } = setup({
      mode: "remux",
      finalized: false,
    });
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 120,
      },
      configurable: true,
    });
    act(() => view.result.current.seekExact(2_000));
    expect(setStartSeconds).toHaveBeenCalledWith(2_000);
    expect(pendingSeekRef.current).toBe(0); // the new anchored file starts at media 0 ≈ target
    expect(dispatch).toHaveBeenCalledWith({ type: "position", position: 2_000 });
    expect(videoRef.current.currentTime).toBe(0);
  });

  it("seekExact seeks a growing remux natively inside its downloaded bytes", () => {
    const { view, videoRef, setStartSeconds } = setup({ mode: "remux", finalized: false });
    Object.defineProperty(videoRef.current, "buffered", {
      value: {
        length: 1,
        start: () => 0,
        end: () => 120,
      },
      configurable: true,
    });
    act(() => view.result.current.seekExact(100));
    expect(videoRef.current.currentTime).toBe(100);
    expect(setStartSeconds).not.toHaveBeenCalled();
  });
});
