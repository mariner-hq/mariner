import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { onlineManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";

import { apiOk } from "@/test/api";
import { snapshot } from "./playback-snapshot";
import { usePositionPersistence } from "@/features/player/hooks/use-position-persistence";
import { makeItem } from "@/test/factories";
import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import { useHomeFeed, useProgressMap } from "@/hooks/use-items";
import {
  useHlsSession,
  useMarkers,
  useNextUp,
  usePlaybackLaunch,
  useSubtitleTracks,
  useTrickplayManifest,
} from "@/features/player/hooks/use-player-data";
import type { components } from "@/types/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);
vi.mock("@/hooks/use-event-source", () => ({ useSseEvents: vi.fn() }));

const hlsGetMock = mocks("streaming.items.hls.get");
const subtitlesGetMock = mocks("subtitles.items.subtitles.get");
const trickplayGetMock = mocks("items.trickplay.get");
const nextUpGetMock = mocks("playback.items.next_up.get");
const playbackStateGetMock = mocks("playback.items.playback_sync.post");

type HlsSessionResponse = components["schemas"]["HlsSessionResponse"];

/** A QueryClient with retries off; the hooks' retry policies are exercised by
 *  the provider integration tests, which run on real timers. */
function wrapper() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

function mockHlsSession(overrides: Partial<HlsSessionResponse> = {}): HlsSessionResponse {
  return {
    session_id: "sess-1",
    master_playlist_url: "/api/v1/hls/sess-1/master.m3u8",
    active_tiers: ["1080p", "720p"],
    duration_seconds: 2_590,
    start_seconds: 0,
    delivered_mode: "sdr",
    ...overrides,
  };
}

beforeEach(() => {
  mocks("streaming.hls.deleteById.delete").mockReset().mockResolvedValue(apiOk(undefined));
  hlsGetMock.mockReset();
  subtitlesGetMock.mockReset();
  trickplayGetMock.mockReset();
  nextUpGetMock.mockReset();
  playbackStateGetMock.mockReset();
});

describe("useHlsSession", () => {
  it("drains a late unrelated reader even while the next mint is stalled", async () => {
    const detach = mocks("streaming.hls.deleteById.delete");
    let finish = () => {};
    const held = new Promise<void>((resolve) => { finish = resolve; });
    hlsGetMock.mockImplementationOnce(async () => {
      await held;
      return apiOk(mockHlsSession());
    }).mockImplementationOnce(() => new Promise(() => {}));
    const first = renderHook(() => useHlsSession("first", 0, "hls"), { wrapper: wrapper() });
    first.unmount();
    const second = renderHook(() => useHlsSession("other", 0, "hls"), { wrapper: wrapper() });
    expect(hlsGetMock).toHaveBeenCalledTimes(2);
    await act(async () => { finish(); });
    expect(detach).toHaveBeenCalledWith("sess-1", expect.objectContaining({
      client_session_id: expect.any(String),
    }), { keepalive: true });
    second.unmount();
  });

  it.each(["older", "newer"])("keeps a shared producer when the %s request resolves first", async (first) => {
    const detach = mocks("streaming.hls.deleteById.delete");
    let older!: () => void;
    let newer!: () => void;
    const oldResponse = new Promise<void>((resolve) => { older = resolve; });
    const newResponse = new Promise<void>((resolve) => { newer = resolve; });
    hlsGetMock
      .mockImplementationOnce(async () => { await oldResponse; return apiOk(mockHlsSession()); })
      .mockImplementationOnce(async () => { await newResponse; return apiOk(mockHlsSession()); });
    const { result, rerender, unmount } = renderHook(
      (start: number) => useHlsSession("item-1", start, "hls"),
      { initialProps: 90, wrapper: wrapper() },
    );
    rerender(91);
    await waitFor(() => expect(hlsGetMock).toHaveBeenCalledTimes(2));
    for (const resolve of first === "older" ? [older, newer] : [newer, older]) {
      await act(async () => { resolve(); });
      expect(detach).not.toHaveBeenCalled();
    }
    await waitFor(() => expect(result.current.query.data?.session_id).toBe("sess-1"));
    unmount();
    expect(detach).toHaveBeenCalledOnce();
    expect(detach).toHaveBeenCalledWith("sess-1", expect.objectContaining({ client_session_id: expect.any(String) }), { keepalive: true });
  });

  it("mints a session with the start offset and the per-tab client id", async () => {
    hlsGetMock.mockResolvedValue(apiOk(mockHlsSession()));
    const { result } = renderHook(() => useHlsSession("item-1", 90, "hls"), { wrapper: wrapper() });

    await waitFor(() => expect(result.current.query.data?.session_id).toBe("sess-1"));
    expect(hlsGetMock).toHaveBeenCalledWith(
      "item-1",
      expect.objectContaining({ start_seconds: 90, client_session_id: expect.any(String) }),
    );
  });

  it("mints with subtitle_track_id and refetches when the burned track changes", async () => {
    hlsGetMock.mockResolvedValue(apiOk(mockHlsSession()));
    type Props = { subtitleTrackId: string | null };
    const initialProps: Props = { subtitleTrackId: null };
    const { rerender } = renderHook(
      ({ subtitleTrackId }) =>
        useHlsSession("item-1", 0, "hls", false, subtitleTrackId),
      { initialProps, wrapper: wrapper() },
    );

    await waitFor(() => expect(hlsGetMock).toHaveBeenCalledTimes(1));
    expect(hlsGetMock.mock.calls[0][1]).not.toHaveProperty("subtitle_track_id");

    rerender({ subtitleTrackId: "sub-pgs" });
    await waitFor(() => expect(hlsGetMock).toHaveBeenCalledTimes(2));
    expect(hlsGetMock).toHaveBeenLastCalledWith(
      "item-1",
      expect.objectContaining({ start_seconds: 0, subtitle_track_id: "sub-pgs" }),
    );
  });

  it("does not mint before the start offset and playback mode are decided", async () => {
    type Props = { startSeconds: number | null; mode: "direct" | "hls" | null };
    const { rerender } = renderHook(
      ({ startSeconds, mode }: Props) => useHlsSession("item-1", startSeconds, mode),
      { initialProps: { startSeconds: null, mode: "hls" }, wrapper: wrapper() },
    );
    expect(hlsGetMock).not.toHaveBeenCalled();

    rerender({ startSeconds: 90, mode: null });
    expect(hlsGetMock).not.toHaveBeenCalled();

    rerender({ startSeconds: 90, mode: "hls" });
    await waitFor(() => expect(hlsGetMock).toHaveBeenCalledTimes(1));
  });

  it("does not mint for an empty item id", async () => {
    renderHook(() => useHlsSession("", 0, "hls"), { wrapper: wrapper() });
    expect(hlsGetMock).not.toHaveBeenCalled();
  });

  it("sends hdr=true only when the explicit HDR mode is requested", async () => {
    hlsGetMock.mockResolvedValue(apiOk(mockHlsSession()));
    const { rerender } = renderHook(
      ({ hdr }: { hdr: boolean }) => useHlsSession("item-1", 0, "hls", false, null, hdr),
      { initialProps: { hdr: false }, wrapper: wrapper() },
    );
    await waitFor(() => expect(hlsGetMock).toHaveBeenCalledTimes(1));
    expect(hlsGetMock.mock.calls[0][1]).not.toHaveProperty("hdr");

    rerender({ hdr: true });
    await waitFor(() => expect(hlsGetMock).toHaveBeenCalledTimes(2));
    expect(hlsGetMock).toHaveBeenLastCalledWith(
      "item-1",
      expect.objectContaining({ hdr: true }),
    );
  });
});

describe("useSubtitleTracks", () => {
  it("fetches the item's subtitle tracks", async () => {
    subtitlesGetMock.mockResolvedValue(apiOk([]));
    const { result } = renderHook(() => useSubtitleTracks("item-1"), { wrapper: wrapper() });

    await waitFor(() => expect(result.current.data).toEqual([]));
    expect(subtitlesGetMock).toHaveBeenCalledWith("item-1");
  });

  it("is disabled for an empty item id", () => {
    renderHook(() => useSubtitleTracks(""), { wrapper: wrapper() });
    expect(subtitlesGetMock).not.toHaveBeenCalled();
  });
});

describe("useTrickplayManifest", () => {
  it("fetches the trickplay manifest", async () => {
    trickplayGetMock.mockResolvedValue(
      apiOk({
        sprite_url: "/sprites.jpg",
        frame_count: 20,
        interval_seconds: 5,
        thumb_width: 320,
        thumb_height: 180,
        tile_columns: 4,
        tile_rows: 5,
        frames: [{ t: 0, x: 0, y: 0 }],
      }),
    );
    const { result } = renderHook(() => useTrickplayManifest("item-1"), { wrapper: wrapper() });

    await waitFor(() => expect(result.current.data?.sprite_url).toBe("/sprites.jpg"));
    expect(trickplayGetMock).toHaveBeenCalledWith("item-1");
  });

  it("picks up a freshly generated sprite on the 5-second retry", async () => {
    vi.useFakeTimers();
    try {
      // First attempt 404s — that kick-starts on-demand generation
      // server-side; the 5-second retry then finds the manifest.
      trickplayGetMock.mockResolvedValueOnce({
        data: undefined,
        error: { code: "not_found", message: "no trickplay" },
      });
      trickplayGetMock.mockResolvedValueOnce(
        apiOk({
          sprite_url: "/sprites.jpg",
          frame_count: 20,
          interval_seconds: 5,
          thumb_width: 320,
          thumb_height: 180,
          tile_columns: 4,
          tile_rows: 5,
          frames: [{ t: 0, x: 0, y: 0 }],
        }),
      );
      const { result } = renderHook(() => useTrickplayManifest("item-1"), {
        wrapper: wrapper(),
      });

      // The initial attempt 404s; the 5-second retry is scheduled, not
      // fired instantly.
      await act(async () => {});
      expect(trickplayGetMock).toHaveBeenCalledTimes(1);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(5_000);
      });
      expect(trickplayGetMock).toHaveBeenCalledTimes(2);
      await vi.waitFor(() => expect(result.current.data?.sprite_url).toBe("/sprites.jpg"));
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("useNextUp", () => {
  it("surfaces the next-up item", async () => {
    nextUpGetMock.mockResolvedValue(apiOk(makeItem({ id: "item-2", title: "Next Episode" })));
    const { result } = renderHook(() => useNextUp("item-1"), { wrapper: wrapper() });

    await waitFor(() => expect(result.current.data?.id).toBe("item-2"));
  });

  it("resolves null when there is no next episode (204/404)", async () => {
    nextUpGetMock.mockResolvedValue({ data: undefined, error: { code: "not_found", message: "none" } });
    const { result } = renderHook(() => useNextUp("item-1"), { wrapper: wrapper() });

    await waitFor(() => expect(result.current.data).toBeNull());
  });
});

it("expires overlapping marker polls independently", async () => {
  vi.useFakeTimers();
  const get = vi.fn().mockResolvedValue(apiOk({ analysis_status: "pending", markers: [] }));
  if (!clientRef.current) throw new Error("Missing test client");
  Object.assign(clientRef.current.items, { markers: { get } });
  const view = renderHook(() => {
    useMarkers("a");
    useMarkers("b");
  }, { wrapper: wrapper() });
  try {
    await act(async () => { await vi.advanceTimersByTimeAsync(65_000); });
    expect(get).toHaveBeenCalledWith("a");
    expect(get).toHaveBeenCalledWith("b");
    const calls = get.mock.calls.length;
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    expect(get).toHaveBeenCalledTimes(calls);
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});

describe("usePlaybackLaunch", () => {
  it.each([[0, 0], [120, 0], [120, 15]])("saves content time across renders (anchor %i, duration available at %i)", async (startSeconds, late) => {
    playbackStateGetMock.mockResolvedValue(apiOk(snapshot()));
    const put = mocks("playback.items.playback_sync.put").mockReset();
    let revision = 0;
    put.mockImplementation((_id, { position_seconds }) => apiOk({
      ...snapshot({ ...state, position_seconds, duration_seconds: 300 }, ++revision), outcome: "applied",
    }));
    const positionRef = { current: 0 };
    const totalDurationRef = { current: late ? 0 : 300 };
    const refs = {
      positionRef, totalDurationRef, wasPlayingRef: { current: false }, videoRef: { current: null },
      unmountRef: { current: { itemId: "item-1", duration: 300, startSeconds } },
      liveRef: { current: { itemId: "item-1", startSeconds, totalDuration: 300, mediaWindowEnd: 0, nextUp: null, nextUpFetched: true } },
    };
    const view = renderHook((playing) => {
      const { writer, query } = usePlaybackLaunch("item-1", "viewer");
      usePositionPersistence({ ...refs, playing, activeItemId: "item-1", enabled: true,
        endSession: vi.fn(), savePosition: { mutate: writer.mutate } });
      return query.isSuccess;
    }, { initialProps: false, wrapper: wrapper() });
    await waitFor(() => expect(view.result.current).toBe(true));
    vi.useFakeTimers();
    try {
      view.rerender(true);
      for (let second = 1; second <= 35; second++) {
        positionRef.current = second;
        if (second === late) totalDurationRef.current = 300;
        view.rerender(true);
        await act(() => vi.advanceTimersByTimeAsync(1000));
      }
      const ticks = [10, 20, 30].filter(t => t >= late);
      expect(put).toHaveBeenCalledTimes(ticks.length);
      ticks.forEach((t, i) => expect(put).toHaveBeenNthCalledWith(i + 1, "item-1",
        expect.objectContaining({ position_seconds: t + startSeconds }), expect.anything()));
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  });

  it.each([false, true])("refreshes Home after a delayed final save and discards stale results (completed %s)", async (completed) => {
    const home = mocks("home.list.get").mockReset();
    let releaseOld = () => {};
    let releaseSave = () => {};
    const old = new Promise<void>(resolve => { releaseOld = resolve; });
    const save = new Promise<void>(resolve => { releaseSave = resolve; });
    const row = makeItem({ id: "item-1", position_seconds: 31, duration_seconds: 100 });
    home.mockImplementationOnce(async () => {
      await old;
      return apiOk({ continue_watching: [{ ...row, position_seconds: 12 }] });
    }).mockResolvedValue(apiOk({ continue_watching: completed ? [] : [row] }));
    playbackStateGetMock.mockResolvedValue(apiOk(snapshot()));
    const put = mocks("playback.items.playback_sync.put").mockReset();
    put.mockImplementationOnce(async () => {
      await save;
      return apiOk({ ...snapshot({ ...state, completed, position_seconds: completed ? 100 : 31 }), outcome: "applied" });
    });
    const view = renderHook((id) => ({
      player: usePlaybackLaunch(id, "viewer"), home: useHomeFeed(), bars: useProgressMap(),
    }), { initialProps: "item-1", wrapper: wrapper() });
    await waitFor(() => expect(view.result.current.player.query.isSuccess).toBe(true));
    view.result.current.player.writer.mutate({ positionSeconds: completed ? 100 : 31, durationSeconds: 100 });
    view.rerender("");
    expect(home).toHaveBeenCalledOnce();
    await act(async () => { releaseSave(); });
    await waitFor(() => expect(view.result.current.home.isSuccess).toBe(true));
    await act(async () => { releaseOld(); });
    expect(view.result.current.bars).toEqual(completed ? {} : { "item-1": 0.31 });
    expect(view.result.current.home.data?.continue_watching).toEqual(completed ? [] : [row]);
    expect(home).toHaveBeenCalledTimes(2);
  });
  it("requires an explicit retry after opening offline, even when connectivity returns", async () => {
    playbackStateGetMock.mockResolvedValue(apiOk({ ...snapshot(), launch_id: "explicit" }));
    onlineManager.setOnline(false);
    try {
      const { result } = renderHook(() => usePlaybackLaunch("item-1", "viewer"), { wrapper: wrapper() });
      await waitFor(() => expect(result.current.query.isError).toBe(true));
      await act(async () => { onlineManager.setOnline(true); });
      expect(playbackStateGetMock).not.toHaveBeenCalled();
      await act(async () => { await result.current.query.refetch(); });
      expect(playbackStateGetMock).toHaveBeenCalledOnce();
    } finally {
      onlineManager.setOnline(true);
    }
  });
  it("does not register another launch after losing the first response", async () => {
    playbackStateGetMock.mockRejectedValueOnce(new TypeError("response lost"))
      .mockResolvedValueOnce(apiOk({ ...snapshot(), launch_id: "unwanted" }));
    const { result } = renderHook(() => usePlaybackLaunch("item-1", "viewer"), { wrapper: wrapper() });
    await waitFor(() => expect(result.current.query.isError).toBe(true));
    expect(playbackStateGetMock).toHaveBeenCalledOnce();
  });
  const state = { media_item_id: "item-1", completed: false, position_seconds: 31, duration_seconds: 100, updated_at: 1 };
  it("keeps the confirmed Home position when a newer sample fails", async () => {
    const home = mocks("home.list.get").mockReset().mockResolvedValue(apiOk({
      continue_watching: [makeItem({ id: "item-1", position_seconds: 31, duration_seconds: 100 })],
    }));
    playbackStateGetMock.mockResolvedValue(apiOk(snapshot(state)));
    const put = mocks("playback.items.playback_sync.put").mockReset()
      .mockResolvedValue({ response: new Response(null, { status: 403 }) });
    const view = renderHook(() => ({
      player: usePlaybackLaunch("item-1", "viewer"), home: useHomeFeed(), bars: useProgressMap(),
    }), { wrapper: wrapper() });
    await waitFor(() => expect(view.result.current.player.query.isSuccess).toBe(true));
    await act(async () => {
      view.result.current.player.writer.mutate({ positionSeconds: 100, durationSeconds: 100 });
    });
    expect(put).toHaveBeenCalledOnce();
    expect(home).toHaveBeenCalledOnce();
    expect(view.result.current.bars).toEqual({ "item-1": 0.31 });
  });
  it.each(["lost", "applied"])("retires a draining chain on account change (%s acknowledgement)", async (outcome) => {
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const put = mocks("playback.items.playback_sync.put").mockReset();
    put.mockImplementationOnce(async () => {
      await held;
      if (outcome === "lost") throw new TypeError("offline");
      return apiOk({ ...snapshot(state), outcome });
    });
    playbackStateGetMock.mockResolvedValueOnce(apiOk(snapshot()))
      .mockResolvedValue(apiOk({ ...snapshot(), viewer_id: "other" }));
    const { result, rerender } = renderHook((viewer) => usePlaybackLaunch("item-1", viewer), {
      initialProps: "viewer", wrapper: wrapper(),
    });
    await waitFor(() => expect(result.current.query.isSuccess).toBe(true));
    const old = result.current.writer;
    old.mutate({ positionSeconds: 31, durationSeconds: 100 });
    old.mutate({ positionSeconds: 53, durationSeconds: 100 });
    rerender("other");
    await waitFor(() => expect(result.current.query.data?.viewer_id).toBe("other"));
    await act(async () => { release(); });
    window.dispatchEvent(new Event("online"));
    old.mutate({ positionSeconds: 70, durationSeconds: 100 });
    expect(put).toHaveBeenCalledOnce();
    expect(put).toHaveBeenCalledWith("item-1", expect.objectContaining({ expected_viewer: "viewer" }), { keepalive: true });
  });

  it("backpressures a full outbox but lets an existing item settle and frees its slot", async () => {
    const put = mocks("playback.items.playback_sync.put").mockReset();
    put.mockRejectedValue(new TypeError("offline"));
    playbackStateGetMock.mockResolvedValue(apiOk(snapshot()));
    const { result, rerender } = renderHook((item) => usePlaybackLaunch(item, "viewer"), {
      initialProps: "", wrapper: wrapper(),
    });
    for (let i = 1; i <= 16; i++) {
      rerender(`item-${i}`);
      await waitFor(() => expect(result.current.query.isSuccess).toBe(true));
      await act(async () => { result.current.writer.mutate({ positionSeconds: 31, durationSeconds: 100 }); });
    }
    rerender("new");
    await waitFor(() => expect(result.current.query.isError).toBe(true));
    expect(playbackStateGetMock).toHaveBeenCalledTimes(16);
    put.mockResolvedValueOnce(apiOk({ ...snapshot(state), outcome: "duplicate" }));
    rerender("item-1");
    await waitFor(() => expect(result.current.query.isSuccess).toBe(true));
    expect(put.mock.calls.at(-1)).toEqual(put.mock.calls[0]);
    rerender("new");
    await waitFor(() => expect(result.current.query.isSuccess).toBe(true));
    expect(playbackStateGetMock).toHaveBeenCalledTimes(18);
  });

  const malformed = [
    { ...snapshot(), state: undefined },
    snapshot({ ...state, media_item_id: "other" }),
    snapshot({ ...state, duration_seconds: 0 }),
    snapshot({ ...state, position_seconds: -1 }),
    { ...snapshot(state), state: { ...state, completed: "false" } },
    snapshot(state, 0),
  ];

  it.each(malformed)("rejects malformed or cross-item discovery %#", async (wire) => {
    playbackStateGetMock.mockResolvedValue(apiOk(wire));
    const { result } = renderHook(() => usePlaybackLaunch("item-1", "viewer"), { wrapper: wrapper() });
    await waitFor(() => expect(result.current.query.isError).toBe(true));
    expect(result.current.query.data).toBeUndefined();
  });

  it.each([...malformed, { ...snapshot(state), viewer_id: "other" }])("fences an invalid acknowledgement %#", async (wire) => {
    const put = mocks("playback.items.playback_sync.put");
    put.mockReset();
    put.mockResolvedValue(apiOk({ ...wire, outcome: "applied" }));
    playbackStateGetMock.mockResolvedValue(apiOk(snapshot()));
    const { result } = renderHook(() => usePlaybackLaunch("item-1", "viewer"), { wrapper: wrapper() });
    await waitFor(() => expect(result.current.query.isSuccess).toBe(true));
    await act(async () => {
      result.current.writer.mutate({ positionSeconds: 31, durationSeconds: 100 });
      result.current.writer.mutate({ positionSeconds: 54, durationSeconds: 100 });
    });
    expect(put).toHaveBeenCalledTimes(1);
  });

  it("surfaces the saved playback position", async () => {
    playbackStateGetMock.mockResolvedValue(
      apiOk(snapshot({ media_item_id: "item-1", completed: false, position_seconds: 90, duration_seconds: 2_590, updated_at: 0 })),
    );
    const { result } = renderHook(() => usePlaybackLaunch("item-1", "viewer"), { wrapper: wrapper() });

    await waitFor(() => expect(result.current.query.data?.state?.position_seconds).toBe(90));
  });

  it("resolves null when no row exists yet", async () => {
    playbackStateGetMock.mockResolvedValue(apiOk(snapshot()));
    const { result } = renderHook(() => usePlaybackLaunch("item-1", "viewer"), { wrapper: wrapper() });

    await waitFor(() => expect(result.current.query.data?.state).toBeNull());
  });
});
