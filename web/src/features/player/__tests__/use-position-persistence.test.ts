import { act, renderHook } from "@testing-library/react";
import { QueryClient } from "@tanstack/react-query";
import type { UseMutationResult } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import { usePositionPersistence } from "@/features/player/hooks/use-position-persistence";
import type { LiveState } from "@/features/player/lib/player-utils";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);
const playbackStatePutMock = mocks("playback.items.playback_state.put");

function makeParts() {
  const videoRef = { current: null as HTMLVideoElement | null };
  const liveRef = {
    current: { itemId: "item-1", startSeconds: 0, totalDuration: 100, mediaWindowEnd: 0, nextUp: null } as LiveState,
  };
  const positionRef = { current: 42 };
  const totalDurationRef = { current: 100 };
  const wasPlayingRef = { current: false };
  const unmountRef = { current: { itemId: "item-1", duration: 100, startSeconds: 0 } };
  const queryClient = new QueryClient();
  const savePosition = {
    mutate: vi.fn(),
  } as unknown as UseMutationResult<void, Error, { positionSeconds: number; durationSeconds: number }>;
  const endSession = vi.fn();
  return { videoRef, liveRef, positionRef, totalDurationRef, wasPlayingRef, unmountRef, queryClient, savePosition, endSession };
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
      queryClient: parts.queryClient,
      itemActive: overrides.itemActive ?? false,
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
  it("persistNow saves the current position and invalidates continue-watching", () => {
    const { view, queryClient } = setup();
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");

    act(() => view.result.current.persistNow());
    expect(playbackStatePutMock).toHaveBeenCalledWith(
      "item-1",
      { position_seconds: 42, duration_seconds: 100 },
      { keepalive: true },
    );
    expect(invalidate).toHaveBeenCalled();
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
        queryClient: parts.queryClient,
        itemActive: false,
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
        queryClient: parts.queryClient,
        itemActive: false,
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
      "item-1",
      { position_seconds: 42, duration_seconds: 100 },
      { keepalive: true },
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
