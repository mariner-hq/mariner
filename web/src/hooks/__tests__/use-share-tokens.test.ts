import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHook } from "@testing-library/react";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { shareTokenKeys } from "@/lib/query-keys";
import { makeMovieEntry } from "@/test/factories";
import { useCreateShareToken, useLibraryShareItems, useRevokeShareToken, useShareTokens } from "@/hooks/use-share-tokens";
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

const listGetMock = mocks("share_tokens.list.get");
const createMock = mocks("share_tokens.list.post");
const revokeMock = mocks("share_tokens.deleteById.delete");
const libraryItemsMock = mocks("libraries.items.get");

type ShareTokenResponse = components["schemas"]["ShareTokenResponse"];

const TOKENS: ShareTokenResponse[] = [
  {
    token: "tok-1",
    scope_type: "library",
    created_by: "u-1",
    created_at: 1,
    library_id: "lib-1",
    item_id: null,
    expires_at: null,
    revoked_at: null,
  },
  {
    token: "tok-2",
    scope_type: "item",
    created_by: "u-1",
    created_at: 0,
    library_id: null,
    item_id: "item-1",
    expires_at: 1000,
    revoked_at: 500,
  },
];

/** Wrapper exposing the QueryClient so invalidation can be asserted. */
function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

beforeEach(() => {
  listGetMock.mockReset();
  createMock.mockReset();
  revokeMock.mockReset();
  libraryItemsMock.mockReset();
});

describe("useShareTokens", () => {
  it("returns the share tokens from the API", async () => {
    listGetMock.mockResolvedValue(apiOk(TOKENS));

    const { result } = renderHookWithProvider(() => useShareTokens());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(TOKENS);
  });

  it("surfaces an API error instead of returning data", async () => {
    listGetMock.mockResolvedValue({
      data: undefined,
      error: { code: "forbidden", message: "admin only" },
    });

    const { result } = renderHookWithProvider(() => useShareTokens());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });
});

describe("useCreateShareToken", () => {
  it("posts the create body and invalidates the list", async () => {
    createMock.mockResolvedValue(apiOk(TOKENS[0]));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useCreateShareToken(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync({ scope_type: "library", scope_id: "lib-1", expires_in_seconds: 24 * 3600 });

    expect(createMock).toHaveBeenCalledWith({ scope_type: "library", scope_id: "lib-1", expires_in_seconds: 24 * 3600 });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: shareTokenKeys.all });
  });

  it("sends null expiry for a never-expiring token", async () => {
    createMock.mockResolvedValue(apiOk(TOKENS[0]));

    const { result } = renderHookWithProvider(() => useCreateShareToken());
    await result.current.mutateAsync({ scope_type: "item", scope_id: "item-1", expires_in_seconds: null });

    expect(createMock).toHaveBeenCalledWith({ scope_type: "item", scope_id: "item-1", expires_in_seconds: null });
  });
});

describe("useRevokeShareToken", () => {
  it("surfaces a failed revoke as an error without invalidating", async () => {
    revokeMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "share token not found" },
      response: new Response(),
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useRevokeShareToken(), { wrapper: createWrapper(queryClient) });
    await expect(result.current.mutateAsync("tok-1")).rejects.toMatchObject({ code: "not_found" });

    expect(revokeMock).toHaveBeenCalledWith("tok-1");
    expect(invalidateSpy).not.toHaveBeenCalledWith({ queryKey: shareTokenKeys.all });
  });

  it("deletes by token and invalidates the list", async () => {
    revokeMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useRevokeShareToken(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync("tok-1");

    expect(revokeMock).toHaveBeenCalledWith("tok-1");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: shareTokenKeys.all });
  });
});

describe("useLibraryShareItems", () => {
  it("fetches the library's items title-sorted for the item picker", async () => {
    const items = [makeMovieEntry({ id: "item-1", title: "The Silent Void" })];
    libraryItemsMock.mockResolvedValue(apiOk({ items, total: 1, offset: 0, limit: 100 }));

    const { result } = renderHookWithProvider(() => useLibraryShareItems("lib-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(libraryItemsMock).toHaveBeenCalledWith("lib-1", { sort: "title", limit: 100 });
    // The picker unwraps the tagged entries to playable items.
    expect(result.current.data).toEqual(items.map((entry) => entry.item));
  });

  it("does not fetch while the library id is empty", () => {
    const { result } = renderHookWithProvider(() => useLibraryShareItems(""));

    expect(result.current.isPending).toBe(true);
    expect(libraryItemsMock).not.toHaveBeenCalled();
  });
});
