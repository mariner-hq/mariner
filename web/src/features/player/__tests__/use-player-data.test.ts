import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";

import { apiOk } from "@/test/api";
import { snapshot } from "./playback-snapshot";
import { makeItem } from "@/test/factories";
import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import {
  useHlsSession,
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

const hlsGetMock = mocks("streaming.items.hls.get");
const subtitlesGetMock = mocks("subtitles.items.subtitles.get");
const trickplayGetMock = mocks("items.trickplay.get");
const nextUpGetMock = mocks("playback.items.next_up.get");
const playbackStateGetMock = mocks("playback.items.playback_sync.get");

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
  hlsGetMock.mockReset();
  subtitlesGetMock.mockReset();
  trickplayGetMock.mockReset();
  nextUpGetMock.mockReset();
  playbackStateGetMock.mockReset();
});

describe("useHlsSession", () => {
  it("mints a session with the start offset and the per-tab client id", async () => {
    hlsGetMock.mockResolvedValue(apiOk(mockHlsSession()));
    const { result } = renderHook(() => useHlsSession("item-1", 90, "hls"), { wrapper: wrapper() });

    await waitFor(() => expect(result.current.data?.session_id).toBe("sess-1"));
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

describe("usePlaybackLaunch", () => {
  const state = { media_item_id: "item-1", completed: false, position_seconds: 31, duration_seconds: 100, updated_at: 1 };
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
