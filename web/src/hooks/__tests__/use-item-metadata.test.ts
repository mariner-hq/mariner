import { beforeEach, describe, expect, it, vi } from "vitest";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import {
  useApplyOverride,
  useClearOverride,
  useItemMetadata,
} from "@/hooks/use-item-metadata";
import { browseKeys, itemKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type MetadataDetailResponse = components["schemas"]["MetadataDetailResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const metadataGetMock = mocks("metadata.items.metadata.get");
const metadataPutMock = mocks("metadata.items.metadata.put");
const metadataDeleteMock = mocks("metadata.items.metadata.delete");

const DETAIL: MetadataDetailResponse = {
  provider: {
    id: "meta-1",
    media_item_id: "item-1",
    title: "Provider Title",
    year: 2001,
    runtime: 120,
    overview: "Provider overview",
    needs_review: false,
    created_at: 1,
    updated_at: 1,
  },
  overrides: [{ field_name: "title", override_value: "Custom Title", updated_at: 2 }],
};

function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

beforeEach(() => {
  metadataGetMock.mockReset();
  metadataPutMock.mockReset();
  metadataDeleteMock.mockReset();
});

describe("use-item-metadata hooks", () => {
  it("useItemMetadata returns the provider row and overrides", async () => {
    metadataGetMock.mockResolvedValue(apiOk(DETAIL));

    const { result } = renderHookWithProvider(() => useItemMetadata("item-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(DETAIL);
    expect(metadataGetMock).toHaveBeenCalledWith("item-1");
  });

  it("useApplyOverride PUTs the field and invalidates item + browse queries", async () => {
    metadataPutMock.mockResolvedValue(apiOk({ field_name: "title", override_value: "New", updated_at: 3 }));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useApplyOverride("item-1"), {
      wrapper: createWrapper(queryClient),
    });
    await result.current.mutateAsync({ fieldName: "title", value: "New" });

    expect(metadataPutMock).toHaveBeenCalledWith("item-1", {
      field_name: "title",
      value: "New",
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: itemKeys.metadata("item-1") });
    expect(invalidateSpy).toHaveBeenCalledWith({
      queryKey: itemKeys.detail("item-1"),
      exact: true,
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: browseKeys.all });
  });

  it("useClearOverride DELETEs the field", async () => {
    metadataDeleteMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useClearOverride("item-1"), {
      wrapper: createWrapper(queryClient),
    });
    await result.current.mutateAsync("title");

    expect(metadataDeleteMock).toHaveBeenCalledWith("item-1", { field_name: "title" });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: itemKeys.metadata("item-1") });
  });

  it("useApplyOverride surfaces a rejected override as an error", async () => {
    metadataPutMock.mockResolvedValue({
      data: undefined,
      error: { code: "invalid_field_value", message: "expected an integer" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => useApplyOverride("item-1"));
    await expect(
      result.current.mutateAsync({ fieldName: "year", value: "abc" }),
    ).rejects.toMatchObject({ code: "invalid_field_value" });
  });
});
