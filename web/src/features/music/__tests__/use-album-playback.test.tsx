import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useAlbumPlayback } from "@/features/music/hooks/use-album-playback";
import { MusicPlaybackContext } from "@/features/player/hooks/use-music-playback";
import { apiOk } from "@/test/api";
import { makeItem } from "@/test/factories";

const { getTracks } = vi.hoisted(() => ({ getTracks: vi.fn() }));
vi.mock("@/lib/client", () => ({
  client: { music: { albums: { items: { get: getTracks } } } },
}));

const play = vi.fn();
const engine = { play, activeId: null, playing: false, toggle: vi.fn() };

function wrapper({ children }: { children: ReactNode }) {
  return <MusicPlaybackContext.Provider value={engine}>{children}</MusicPlaybackContext.Provider>;
}

describe("useAlbumPlayback", () => {
  beforeEach(() => {
    getTracks.mockReset();
    play.mockReset();
  });

  it("uses every page in track order and starts from the requested available track", async () => {
    getTracks
      .mockResolvedValueOnce(apiOk({
        items: [makeItem({ id: "one" }), makeItem({ id: "missing", missing_since: 1 })],
        offset: 0,
        total: 4,
      }))
      .mockResolvedValueOnce(apiOk({ items: [makeItem({ id: "two" }), makeItem({ id: "three" })], offset: 2, total: 4 }));
    const { result } = renderHook(() => useAlbumPlayback("album"), { wrapper });

    await act(() => result.current.play({ trackId: "two" }));

    expect(getTracks).toHaveBeenNthCalledWith(2, "album", { offset: 2, limit: 100 }, { signal: expect.any(AbortSignal) });
    expect(play).toHaveBeenCalledWith(["one", "two", "three"], 1);
    expect(result.current.status).toBe("idle");
  });

  it("does not start an incomplete queue if a later page fails", async () => {
    getTracks.mockResolvedValueOnce(apiOk({ items: [makeItem()], offset: 0, total: 2 })).mockRejectedValueOnce(new Error("offline"));
    const { result } = renderHook(() => useAlbumPlayback("album"), { wrapper });

    await act(() => result.current.play({ shuffle: true }));

    expect(play).not.toHaveBeenCalled();
    expect(result.current.status).toBe("error");
  });
});
