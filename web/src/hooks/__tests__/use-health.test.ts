import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { makeItem } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { useEnrichItem } from "@/hooks/use-enrich-item";
import {
  useApplyProviderMetadata,
  useEnrichShow,
  useHealth,
  useMetadataProviders,
  useRemoveHealthItem,
  useSearchProvider,
} from "@/hooks/use-health";
import { useLibraries } from "@/hooks/use-libraries";
import { useItem } from "@/hooks/use-items";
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
const providersMock = mocks("admin.metadata.providers.get");
const searchMock = mocks("admin.metadata.search.post");
const applyMock = mocks("admin.metadata.apply.post");
const librariesMock = mocks("libraries.list.get");
const itemMock = mocks("items.getById.get");
const deleteItemMock = mocks("items.deleteById.delete");
const enrichMock = mocks("enrichment.items.enrich.post");
const showsEnrichMock = mocks("shows.enrich.post");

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
      items: [{ id: "item-2", title: "Odd" }],
    },
    shows: { count: 0, items: [] },
  },
  fallback: {
    items: { count: 0, items: [] },
    shows: { count: 0, items: [] },
  },
  missing_metadata: {
    items: { count: 0, items: [] },
    shows: { count: 0, items: [] },
  },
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
  showsEnrichMock.mockReset();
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

  it("useEnrichShow posts to /shows/{id}/enrich and refetches health", async () => {
    healthMock.mockResolvedValue(apiOk(REPORT));
    showsEnrichMock.mockResolvedValue(apiOk({ status: 202 }));

    const { result } = renderHookWithProvider(() => ({
      health: useHealth(),
      enrich: useEnrichShow(),
    }));
    await vi.waitFor(() => expect(result.current.health.isSuccess).toBe(true));
    const healthCalls = healthMock.mock.calls.length;

    await result.current.enrich.mutateAsync("show-1");

    expect(showsEnrichMock).toHaveBeenCalledWith("show-1");
    await vi.waitFor(() => expect(healthMock.mock.calls.length).toBeGreaterThan(healthCalls));
  });

  it("useMetadataProviders lists the configured match providers", async () => {
    providersMock.mockResolvedValue(apiOk({ names: ["TMDb", "TVDB"] }));

    const { result } = renderHookWithProvider(() => useMetadataProviders());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(["TMDb", "TVDB"]);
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

  it("useApplyProviderMetadata persists a provider entry and refetches health", async () => {
    healthMock.mockResolvedValue(apiOk(REPORT));
    applyMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => ({
      health: useHealth(),
      apply: useApplyProviderMetadata(),
    }));
    await vi.waitFor(() => expect(result.current.health.isSuccess).toBe(true));
    const healthCalls = healthMock.mock.calls.length;

    await result.current.apply.mutateAsync({ itemId: "item-2", provider: "tmdb", providerId: "27205" });

    expect(applyMock).toHaveBeenCalledWith("item-2", { provider: "tmdb", provider_id: "27205" });
    await vi.waitFor(() => expect(healthMock.mock.calls.length).toBeGreaterThan(healthCalls));
  });
});
