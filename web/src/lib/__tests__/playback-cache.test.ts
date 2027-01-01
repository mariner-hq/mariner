import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { expect, it, vi } from "vitest";
import { snapshot } from "@/features/player/__tests__/playback-snapshot";
import { acceptPlayback } from "@/lib/playback-cache";
import { browseKeys, homeKeys, playerKeys, smartPlaylistKeys } from "@/lib/query-keys";

const state = { media_item_id: "one", position_seconds: 45, duration_seconds: 100, completed: false, updated_at: 1 };

it("defers inactive Home across saves and reads once on return", async () => {
  const cache = new QueryClient();
  const queryFn = vi.fn(async () => "feed");
  const options = { queryKey: homeKeys.feed, queryFn, staleTime: Infinity };
  await cache.fetchQuery(options);
  acceptPlayback(cache, "one", snapshot(state, 1));
  acceptPlayback(cache, "one", snapshot(state, 2));
  expect(queryFn).toHaveBeenCalledOnce();
  const stop = new QueryObserver(cache, options).subscribe(() => {});
  expect(queryFn).toHaveBeenCalledTimes(2);
  stop();
});

it("refreshes historical watched memberships only on completion changes", () => {
  const cache = new QueryClient();
  const keys = [
    [...browseKeys.entries("library", "lib", "title", { watched_eq: "false" }), "visit"],
    [...browseKeys.favorites("title", { watched_eq: "true" }), "visit"],
    smartPlaylistKeys.items("saved"), smartPlaylistKeys.preview({ field: "watched" }, []),
  ];
  acceptPlayback(cache, "one", snapshot(state, 1));
  for (const key of keys) cache.setQueryData(key, "old");
  acceptPlayback(cache, "one", snapshot(state, 2));
  for (const key of keys) expect(cache.getQueryState(key)?.isInvalidated).toBe(false);
  acceptPlayback(cache, "one", snapshot({ ...state, completed: true }, 3));
  for (const key of keys) {
    expect(cache.getQueryState(key)?.isInvalidated).toBe(true);
    cache.setQueryData(key, "completed");
  }
  acceptPlayback(cache, "one", snapshot(null, 4));
  for (const key of keys) expect(cache.getQueryState(key)?.isInvalidated).toBe(true);
});

it("cancels the first episode batch before refreshing an acknowledged item", async () => {
  const cache = new QueryClient();
  const queryKey = playerKeys.episodeProgress(["one"], "viewer");
  let release = () => {};
  const first = new Promise<string>(resolve => { release = () => resolve("stale"); });
  const queryFn = vi.fn().mockReturnValueOnce(first).mockResolvedValue("fresh");
  const stop = new QueryObserver(cache, { queryKey, queryFn }).subscribe(() => {});
  acceptPlayback(cache, "one", snapshot(state));
  await vi.waitFor(() => expect(cache.getQueryData(queryKey)).toBe("fresh"));
  release();
  await first;
  expect(cache.getQueryData(queryKey)).toBe("fresh");
  stop();
});
