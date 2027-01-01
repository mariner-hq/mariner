import { act, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useMusicArtist, useMusicArtists } from "@/features/music/hooks/use-music";
import { apiOk } from "@/test/api";
import { renderHookWithProvider } from "@/test/render-page";

const { artists, detail } = vi.hoisted(() => ({ artists: vi.fn(), detail: vi.fn() }));
vi.mock("@/lib/client", () => ({
  client: { music: { artists: { page: { get: artists }, getById: { get: detail } } } },
}));

it("uses the artist page route and explicitly pages embedded albums", async () => {
  artists.mockResolvedValueOnce(apiOk({ items: [{ id: "a" }], offset: 0, limit: 1, has_more: true }))
    .mockResolvedValueOnce(apiOk({ items: [{ id: "b" }], offset: 1, limit: 1, has_more: false }));
  detail.mockResolvedValue(apiOk({ artist: { album_count: 1 }, albums: [{ id: "album" }], offset: 0 }));
  const { result } = renderHookWithProvider(() => ({ list: useMusicArtists(), artist: useMusicArtist("a") }));
  await waitFor(() => expect(result.current.list.hasMore).toBe(true));
  expect(detail).toHaveBeenCalledWith("a", { offset: 0 }, expect.anything());
  act(() => result.current.list.loadMore());
  await waitFor(() => expect(result.current.list.items.map(item => item.id)).toEqual(["a", "b"]));
  expect(artists).toHaveBeenLastCalledWith({ offset: 1 }, expect.anything());
  expect(result.current.list.hasMore).toBe(false);
});
