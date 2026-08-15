import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHook } from "@testing-library/react";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useEnrichItem } from "@/hooks/use-enrich-item";
import { healthKeys, itemKeys } from "@/lib/query-keys";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const enrichMock = mocks("enrichment.items.enrich.post");

/** Wrapper exposing the QueryClient so invalidation can be asserted. */
function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

beforeEach(() => {
  enrichMock.mockReset();
});

describe("use-enrich-item hook", () => {
  it("posts the item id and invalidates health and the item detail", async () => {
    enrichMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useEnrichItem(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync("item-1");

    expect(enrichMock).toHaveBeenCalledWith("item-1");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: healthKeys.all });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: itemKeys.detail("item-1") });
  });

  it("surfaces a failed enrich request as an error", async () => {
    enrichMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "item not found" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => useEnrichItem());
    await expect(result.current.mutateAsync("item-1")).rejects.toMatchObject({ code: "not_found" });

    expect(enrichMock).toHaveBeenCalledWith("item-1");
  });
});
