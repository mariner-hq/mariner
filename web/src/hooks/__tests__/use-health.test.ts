import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider, useQuery, useQueryClient } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { makeItem } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { FakeEventSource } from "@/test/mocks/event-source";
import { useEnrichItem } from "@/hooks/use-enrich-item";
import {
  useApplyProviderMetadata,
  useApplyShowMetadata,
  useEnrichmentCompletion,
  useHealth,
  useMetadataProviders,
  useNeedsReviewPage,
  useRemoveHealthItem,
  useSearchProvider,
  useSearchShowProvider,
} from "@/hooks/use-health";
import { useLibraries } from "@/hooks/use-libraries";
import { useItem } from "@/hooks/use-items";
import { browseKeys, healthKeys, itemKeys, playerKeys, showKeys } from "@/lib/query-keys";
import { apiOk } from "@/test/api";
import type { components } from "@/types/api";

type HealthReportResponse = components["schemas"]["HealthReportResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const healthMock = mocks("admin.health.get");
const needsReviewMock = mocks("admin.needs_review.get");
const providersMock = mocks("admin.metadata.providers.get");
const searchMock = mocks("admin.metadata.search.post");
const applyMock = mocks("admin.metadata.apply.post");
const showSearchMock = mocks("admin.shows.metadata.search.post");
const showApplyMock = mocks("admin.shows.metadata.apply.post");
const librariesMock = mocks("libraries.list.get");
const itemMock = mocks("items.getById.get");
const deleteItemMock = mocks("items.deleteById.delete");
const enrichMock = mocks("enrichment.items.enrich.post");

const REPORT: HealthReportResponse = {
  checked_at: 1_700_000_000,
  summary: "attention",
  missing: {
    count: 1,
    items: [{ id: "item-1", path: "/media/movies/gone.mkv", reason: "missing", title: "Gone" }],
  },
  needs_review: {
    items: {
      count: 1,
      items: [{ id: "item-2", title: "Odd", path: "/media/movies/odd.mkv", media_type: "movie" }],
    },
    shows: { count: 0, items: [] },
  },
  unmatched: { items: { count: 0, items: [] }, shows: { count: 0, items: [] } },
  fallback: {
    items: { count: 0, items: [] },
    shows: { count: 0, items: [] },
  },
  missing_metadata: {
    items: { count: 0, items: [] },
    shows: { count: 0, items: [] },
  },
  collisions: { count: 0, truncated: false, items: [] },
  episode_gaps: { count: 0, truncated: false, shows: [] },
  libraries: [
    {
      library_id: "lib-1",
      name: "Movies",
      scan_status: "idle",
      enrichment_status: "done",
      enrichment_done: 17,
      enrichment_total: 17,
      enrichment_failed: 0,
      probe_status: "done",
      probe_done: 15,
      probe_total: 15,
      probe_failed: 0,
    },
  ],
};

beforeEach(() => {
  healthMock.mockReset();
  providersMock.mockReset();
  searchMock.mockReset();
  applyMock.mockReset();
  librariesMock.mockReset();
  itemMock.mockReset();
  deleteItemMock.mockReset();
  enrichMock.mockReset();
  showSearchMock.mockReset();
  showApplyMock.mockReset();
  // `useHealth` subscribes to the SSE feed for live refresh; jsdom has no EventSource.
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("use-health hooks", () => {
  it("useHealth returns the aggregate health report from the API", async () => {
    healthMock.mockResolvedValue(apiOk(REPORT));

    const { result } = renderHookWithProvider(() => useHealth());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(REPORT);
  });

  it("useHealth surfaces an API error with no data", async () => {
    healthMock.mockRejectedValue({ code: "forbidden", message: "Admin only" });

    const { result } = renderHookWithProvider(() => useHealth());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });

  it("useNeedsReviewPage pages one column of the unified needs-review list", async () => {
    needsReviewMock.mockResolvedValue(
      apiOk({
        type: "movie",
        total: 2,
        page: 1,
        limit: 25,
        items: [
          {
            id: "item-2",
            title: "Odd",
            path: "/media/movies/odd.mkv",
            media_type: "movie",
            reason: null,
            bucket: "needs_review",
          },
        ],
        shows: [],
        orphan_extras: 0,
      }),
    );

    const { result } = renderHookWithProvider(() => useNeedsReviewPage("movie", 1));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(needsReviewMock).toHaveBeenCalledWith({ type: "movie", page: 1, limit: 25 });
    expect(result.current.data?.total).toBe(2);
    expect(result.current.data?.items[0]?.bucket).toBe("needs_review");
  });

  it("useRemoveHealthItem removes the item and refetches health, libraries, and the item detail", async () => {
    healthMock.mockResolvedValue(apiOk(REPORT));
    librariesMock.mockResolvedValue(apiOk([]));
    itemMock.mockResolvedValue(apiOk(makeItem({ id: "item-1" })));
    deleteItemMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => ({
      health: useHealth(),
      libraries: useLibraries(),
      detail: useItem("item-1"),
      remove: useRemoveHealthItem(),
    }));
    await vi.waitFor(() => expect(result.current.health.isSuccess).toBe(true));
    await vi.waitFor(() => expect(result.current.libraries.isSuccess).toBe(true));
    await vi.waitFor(() => expect(result.current.detail.isSuccess).toBe(true));

    const healthCalls = healthMock.mock.calls.length;
    const librariesCalls = librariesMock.mock.calls.length;
    const itemCalls = itemMock.mock.calls.length;

    await result.current.remove.mutateAsync("item-1");

    expect(deleteItemMock).toHaveBeenCalledWith("item-1");
    await vi.waitFor(() => expect(healthMock.mock.calls.length).toBeGreaterThan(healthCalls));
    await vi.waitFor(() => expect(librariesMock.mock.calls.length).toBeGreaterThan(librariesCalls));
    await vi.waitFor(() => expect(itemMock.mock.calls.length).toBeGreaterThan(itemCalls));
  });

  it("useRemoveHealthItem surfaces a failed delete as an error", async () => {
    healthMock.mockResolvedValue(apiOk(REPORT));
    deleteItemMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "item not found" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => ({
      health: useHealth(),
      remove: useRemoveHealthItem(),
    }));
    await vi.waitFor(() => expect(result.current.health.isSuccess).toBe(true));

    await expect(result.current.remove.mutateAsync("item-1")).rejects.toMatchObject({ code: "not_found" });

    expect(deleteItemMock).toHaveBeenCalledWith("item-1");
  });

  it("useEnrichItem posts to /items/{id}/enrich and refetches health", async () => {
    healthMock.mockResolvedValue(apiOk(REPORT));
    enrichMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => ({
      health: useHealth(),
      enrich: useEnrichItem(),
    }));
    await vi.waitFor(() => expect(result.current.health.isSuccess).toBe(true));
    const healthCalls = healthMock.mock.calls.length;

    await result.current.enrich.mutateAsync("item-2");

    expect(enrichMock).toHaveBeenCalledWith("item-2");
    await vi.waitFor(() => expect(healthMock.mock.calls.length).toBeGreaterThan(healthCalls));
  });

  it("useMetadataProviders lists the configured providers and per-type defaults", async () => {
    providersMock.mockResolvedValue(
      apiOk({ names: ["TMDb", "TVDB"], defaults: { movie: "TMDb", tv: "TVDB" } }),
    );

    const { result } = renderHookWithProvider(() => useMetadataProviders());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual({
      names: ["TMDb", "TVDB"],
      defaults: { movie: "TMDb", tv: "TVDB" },
    });
  });

  it("useSearchProvider searches one provider for an item and returns candidates", async () => {
    searchMock.mockResolvedValue(
      apiOk([
        { provider_id: "27205", title: "Example Title", year: 2010, media_type: "movie" },
        { provider_id: "999", title: "Example Title", year: 2002, media_type: "movie" },
      ]),
    );

    const { result } = renderHookWithProvider(() => useSearchProvider());
    await result.current.mutateAsync({ itemId: "item-2", provider: "tmdb", query: "example_title" });

    expect(searchMock).toHaveBeenCalledWith("item-2", { provider: "tmdb", query: "example_title" });
    await vi.waitFor(() => expect(result.current.data).toHaveLength(2));
  });

  it("useSearchShowProvider searches one provider for a show", async () => {
    showSearchMock.mockResolvedValue(
      apiOk([{ provider_id: "tvdb-tv-99", title: "New Show", year: 2008, media_type: "tv" }]),
    );

    const { result } = renderHookWithProvider(() => useSearchShowProvider());
    await result.current.mutateAsync({ showId: "show-1", provider: "tvdb", query: "new show" });

    expect(showSearchMock).toHaveBeenCalledWith("show-1", { provider: "tvdb", query: "new show" });
    await vi.waitFor(() => expect(result.current.data).toHaveLength(1));
  });

  it.each(["movie", "show", "bulk"])("retires initial catalog reads after %s Apply without restarting playback", async (source) => {
    applyMock.mockResolvedValue(apiOk(undefined));
    showApplyMock.mockResolvedValue(apiOk(undefined));
    let release = () => {};
    const pending = new Promise<void>((resolve) => { release = resolve; });
    let applied = false;
    const read = async () => {
      if (applied) return "new";
      await pending;
      return "old";
    };
    const transport = vi.fn(async () => { await pending; return "active"; });
    const { result } = renderHookWithProvider(() => ({
      movie: useApplyProviderMetadata(),
      show: useApplyShowMetadata(),
      artwork: useEnrichmentCompletion(),
      next: useQuery({ queryKey: playerKeys.nextUp("previous"), queryFn: read, staleTime: 60_000 }),
      related: useQuery({ queryKey: browseKeys.related("movie", "viewer"), queryFn: read }),
      series: useQuery({ queryKey: showKeys.related("show", "viewer"), queryFn: read }),
      hls: useQuery({ queryKey: playerKeys.hls("previous", 0), queryFn: transport }),
    }));
    expect(result.current.next.isFetching).toBe(true);
    applied = true;
    if (source === "movie") {
      await result.current.movie.mutateAsync({ itemId: "movie", provider: "tmdb", providerId: "1" });
    } else if (source === "show") {
      await result.current.show.mutateAsync({ showId: "show", provider: "tvdb", providerId: "2" });
    } else {
      FakeEventSource.instances[0].emit("job.updated", { kind: "enrich", status: "succeeded" });
    }
    release();
    await vi.waitFor(() => expect(result.current.hls.data).toBe("active"));
    expect(transport).toHaveBeenCalledOnce();
    expect(result.current.next.data).toBe("new");
    expect(result.current.related.data).toBe("new");
    expect(result.current.series.data).toBe("new");
  });

  it("useApplyProviderMetadata persists a provider entry and refetches health", async () => {
    healthMock.mockResolvedValue(apiOk(REPORT));
    applyMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => ({
      health: useHealth(),
      apply: useApplyProviderMetadata(),
      next: useQuery({
        queryKey: playerKeys.nextUp("previous"),
        queryFn: async () => "US episode",
        initialData: null,
        staleTime: 60_000,
      }),
      cache: useQueryClient(),
    }));
    await vi.waitFor(() => expect(result.current.health.isSuccess).toBe(true));
    const healthCalls = healthMock.mock.calls.length;

    const related = [...browseKeys.all, "related", "another-movie", "profile"];
    const session = playerKeys.hls("previous", 0);
    result.current.cache.setQueryData(session, "active");
    expect(result.current.next.data).toBeNull();
    result.current.cache.setQueryData(related, ["item-2"]);
    await result.current.apply.mutateAsync({ itemId: "item-2", provider: "tmdb", providerId: "27205" });
    expect(result.current.cache.getQueryState(related)?.isInvalidated).toBe(true);
    await vi.waitFor(() => expect(result.current.next.data).toBe("US episode"));
    expect(result.current.cache.getQueryState(session)?.isInvalidated).toBe(false);

    expect(applyMock).toHaveBeenCalledWith("item-2", { provider: "tmdb", provider_id: "27205" });
    await vi.waitFor(() => expect(healthMock.mock.calls.length).toBeGreaterThan(healthCalls));
  });

  it("useApplyShowMetadata persists a provider entry for a show and refetches health", async () => {
    healthMock.mockResolvedValue(apiOk(REPORT));
    showApplyMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => ({
      health: useHealth(),
      apply: useApplyShowMetadata(),
      cache: useQueryClient(),
    }));
    await vi.waitFor(() => expect(result.current.health.isSuccess).toBe(true));
    const healthCalls = healthMock.mock.calls.length;

    const browse = browseKeys.scope("show", "show-1");
    const next = playerKeys.nextUp("previous");
    result.current.cache.setQueryData(next, "UK episode");
    result.current.cache.setQueryData(browse, ["episode"]);
    await result.current.apply.mutateAsync({ showId: "show-1", provider: "tvdb", providerId: "tvdb-tv-99" });
    expect(result.current.cache.getQueryState(browse)?.isInvalidated).toBe(true);
    expect(result.current.cache.getQueryState(next)?.isInvalidated).toBe(true);

    expect(showApplyMock).toHaveBeenCalledWith("show-1", {
      provider: "tvdb",
      provider_id: "tvdb-tv-99",
    });
    await vi.waitFor(() => expect(healthMock.mock.calls.length).toBeGreaterThan(healthCalls));
  });

  it("useHealth ignores enrichment progress ticks until the terminal run_complete tick", () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    renderHook(() => useHealth(), {
      wrapper: ({ children }: { children: ReactNode }) =>
        createElement(QueryClientProvider, { client: queryClient }, children),
    });
    invalidateSpy.mockClear();

    // Intermediate ticks are high-frequency progress, not a state change.
    FakeEventSource.instances[0].emit("enrichment.progress", {
      library_id: "lib-1",
      done: 10,
      total: 40,
      run_complete: false,
    });
    expect(invalidateSpy).not.toHaveBeenCalledWith({ queryKey: healthKeys.all });

    FakeEventSource.instances[0].emit("enrichment.progress", {
      library_id: "lib-1",
      done: 40,
      total: 40,
      run_complete: true,
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: healthKeys.all });

    invalidateSpy.mockClear();
    FakeEventSource.instances[0].emit("scan.completed", { library_id: "lib-1" });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: healthKeys.all });

    invalidateSpy.mockClear();
    FakeEventSource.instances[0].reconnect();
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: healthKeys.all });
  });

  it("refreshes descendants and mutable artwork even after leaving health", async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const keys = [itemKeys.detail("episode"), itemKeys.images("episode"), showKeys.seasonItems("season"), browseKeys.all, playerKeys.nextUp("previous")];
    for (const key of keys) queryClient.setQueryData(key, "old");
    const { result } = renderHook(() => useEnrichmentCompletion(), {
      wrapper: ({ children }: { children: ReactNode }) =>
        createElement(QueryClientProvider, { client: queryClient }, children),
    });
    const poster = "/api/v1/shows/show/images/poster";
    const before = result.current(poster);
    invalidateSpy.mockClear();

    FakeEventSource.instances[0].emit("job.updated", { kind: "enrich", status: "running" });
    expect(invalidateSpy).not.toHaveBeenCalledWith({ queryKey: healthKeys.all });

    FakeEventSource.instances[0].emit("job.updated", { kind: "enrich", status: "succeeded" });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: healthKeys.all });
    for (const key of keys) expect(queryClient.getQueryState(key)?.isInvalidated).toBe(true);
    await vi.waitFor(() => expect(result.current(poster)).not.toBe(before));
    expect(result.current("https://example.test/cover.jpg")).toBe("https://example.test/cover.jpg");

    invalidateSpy.mockClear();
    FakeEventSource.instances[0].emit("job.updated", { kind: "probe", status: "succeeded" });
    expect(invalidateSpy).not.toHaveBeenCalledWith({ queryKey: healthKeys.all });
  });
});
