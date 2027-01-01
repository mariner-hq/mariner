import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { usePositionPersistence } from "@/features/player/hooks/use-position-persistence";
import type { LiveState } from "@/features/player/lib/player-utils";

const playbackStatePutMock = vi.fn();

function makeParts() {
  const videoRef = { current: null as HTMLVideoElement | null };
  const liveRef = {
    current: { itemId: "item-1", startSeconds: 0, totalDuration: 100, mediaWindowEnd: 0, nextUp: null } as LiveState,
  };
  const positionRef = { current: 42 };
  const totalDurationRef = { current: 100 };
  const wasPlayingRef = { current: false };
  const unmountRef = { current: { itemId: "item-1", duration: 100, startSeconds: 0 } };
  const savePosition = { mutate: playbackStatePutMock };
  const endSession = vi.fn();
  return { videoRef, liveRef, positionRef, totalDurationRef, wasPlayingRef, unmountRef, savePosition, endSession };
}

function setup(overrides: { playing?: boolean; itemActive?: boolean; enabled?: boolean } = {}) {
  const parts = makeParts();
  const view = renderHook(() =>
    usePositionPersistence({
      videoRef: parts.videoRef,
      liveRef: parts.liveRef,
      positionRef: parts.positionRef,
      totalDurationRef: parts.totalDurationRef,
      wasPlayingRef: parts.wasPlayingRef,
      unmountRef: parts.unmountRef,
      savePosition: parts.savePosition,
      activeItemId: overrides.itemActive === false ? "" : "item-1",
      enabled: overrides.enabled ?? true,
      endSession: parts.endSession,
      playing: overrides.playing ?? false,
    }),
  );
  return { view, ...parts };
}

beforeEach(() => {
  playbackStatePutMock.mockReset();
  playbackStatePutMock.mockResolvedValue({ data: undefined, error: undefined });
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("usePositionPersistence", () => {
  it("persistNow submits the current position to the writer", () => {
    const { view } = setup();

    act(() => view.result.current.persistNow());
    expect(playbackStatePutMock).toHaveBeenCalledWith(
      { positionSeconds: 42, durationSeconds: 100 },
    );
  });

  it("starts a fresh interval on replacement and stops it on pause and teardown", () => {
    const parts = makeParts();
    const view = renderHook(({ activeItemId, playing }) =>
      usePositionPersistence({ ...parts, activeItemId, playing, enabled: true }),
    { initialProps: { activeItemId: "item-1", playing: true } });
    vi.advanceTimersByTime(9000);
    parts.liveRef.current.itemId = "item-2";
    view.rerender({ activeItemId: "item-2", playing: true });
    vi.advanceTimersByTime(9000);
    expect(playbackStatePutMock).not.toHaveBeenCalled();
    view.rerender({ activeItemId: "item-2", playing: false });
    vi.advanceTimersByTime(20000);
    expect(playbackStatePutMock).toHaveBeenCalledOnce();
    view.rerender({ activeItemId: "item-2", playing: true });
    view.unmount();
    vi.advanceTimersByTime(20000);
    expect(playbackStatePutMock).toHaveBeenCalledTimes(2);
  });

  it("persists every 10s while playing", async () => {
    const { savePosition } = setup({ playing: true });
    expect(savePosition.mutate).not.toHaveBeenCalled();

    await act(async () => {
      vi.advanceTimersByTime(10_000);
    });
    expect(savePosition.mutate).toHaveBeenCalledWith({ positionSeconds: 42, durationSeconds: 100 });
  });

  it("persists once on the playing → paused transition", () => {
    const parts = makeParts();
    const playing = { value: true };
    const view = renderHook(() =>
      usePositionPersistence({
        videoRef: parts.videoRef,
        liveRef: parts.liveRef,
        positionRef: parts.positionRef,
        totalDurationRef: parts.totalDurationRef,
        wasPlayingRef: parts.wasPlayingRef,
        unmountRef: parts.unmountRef,
        savePosition: parts.savePosition,
        activeItemId: "item-1",
        enabled: true,
        endSession: parts.endSession,
        playing: playing.value,
      }),
    );

    playing.value = false;
    act(() => view.rerender());
    expect(parts.savePosition.mutate).toHaveBeenCalledWith({ positionSeconds: 42, durationSeconds: 100 });
  });

  it("does not re-persist when paused stays paused", () => {
    const parts = makeParts();
    const playing = { value: false };
    const view = renderHook(() =>
      usePositionPersistence({
        videoRef: parts.videoRef,
        liveRef: parts.liveRef,
        positionRef: parts.positionRef,
        totalDurationRef: parts.totalDurationRef,
        wasPlayingRef: parts.wasPlayingRef,
        unmountRef: parts.unmountRef,
        savePosition: parts.savePosition,
        activeItemId: "item-1",
        enabled: true,
        endSession: parts.endSession,
        playing: playing.value,
      }),
    );
    act(() => view.rerender());
    expect(parts.savePosition.mutate).not.toHaveBeenCalled();
  });

  it("persists on unmount with the latest ref values (refresh/close)", () => {
    const { view } = setup();
    view.unmount();
    expect(playbackStatePutMock).toHaveBeenCalledWith(
      { positionSeconds: 42, durationSeconds: 100 },
    );
  });

  it("persists and ends the session on pagehide while an item is open", () => {
    const { endSession } = setup({ itemActive: true });
    act(() => {
      window.dispatchEvent(new Event("pagehide"));
    });
    expect(playbackStatePutMock).toHaveBeenCalled();
    expect(endSession).toHaveBeenCalled();
  });

  it("persists on pagehide in direct mode — no session to end, the position must still land", () => {
    // Direct mode has no HLS session, but pagehide must still persist the position.
    setup({ itemActive: true });
    act(() => {
      window.dispatchEvent(new Event("pagehide"));
    });
    expect(playbackStatePutMock).toHaveBeenCalled();
  });

  it("does not listen for pagehide without an open item", () => {
    const { endSession } = setup({ itemActive: false });
    act(() => {
      window.dispatchEvent(new Event("pagehide"));
    });
    expect(playbackStatePutMock).not.toHaveBeenCalled();
    expect(endSession).not.toHaveBeenCalled();
  });

  it("makes no client writes in party mode (persistNow, interval, pause, pagehide, unmount)", async () => {
    const { savePosition, endSession, view } = setup({
      playing: true,
      itemActive: true,
      enabled: false,
    });
    act(() => view.result.current.persistNow());
    await act(async () => {
      vi.advanceTimersByTime(10_000);
    });
    act(() => {
      window.dispatchEvent(new Event("pagehide"));
    });
    act(() => {
      view.rerender();
    });
    view.unmount();
    expect(playbackStatePutMock).not.toHaveBeenCalled();
    expect(savePosition.mutate).not.toHaveBeenCalled();
    expect(endSession).not.toHaveBeenCalled();
  });
});
