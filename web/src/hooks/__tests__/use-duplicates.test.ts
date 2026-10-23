import { beforeEach, describe, expect, it, vi } from "vitest";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import {
  useDuplicates,
  useResolveDuplicates,
  useResolvedDuplicates,
  useUndoDuplicateResolution,
} from "@/hooks/use-duplicates";
import { duplicateKeys, libraryKeys } from "@/lib/query-keys";
import { apiOk } from "@/test/api";
import type { components } from "@/types/api";

type DuplicateGroupResponse = components["schemas"]["DuplicateGroupResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const duplicatesMock = mocks("admin.duplicates.get");
const resolvedMock = mocks("admin.duplicates.resolved.get");
const resolveMock = mocks("admin.duplicates.resolve.post");
const undoMock = mocks("admin.duplicates.undo.post");

const GROUP: DuplicateGroupResponse = {
  group_key: "identity:tmdb:603",
  reason: "identity",
  size: 4_294_967_296,
  duration_seconds: 5400,
  item_count: 2,
  items: [
    { id: "item-1", title: "Movie", path: "/media/movies/movie.mkv", library_name: "Movies", size: 2_147_483_648 },
    { id: "item-2", title: "Movie", path: "/media/movies/movie-copy.mkv", library_name: "Movies", size: 2_147_483_648 },
  ],
};

function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

beforeEach(() => {
  duplicatesMock.mockReset();
  resolvedMock.mockReset();
  resolveMock.mockReset();
  undoMock.mockReset();
});

describe("use-duplicates hooks", () => {
  it("useDuplicates returns the unresolved groups", async () => {
    duplicatesMock.mockResolvedValue(apiOk([GROUP]));

    const { result } = renderHookWithProvider(() => useDuplicates());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual([GROUP]);
  });

  it("useResolvedDuplicates returns the resolved list", async () => {
    resolvedMock.mockResolvedValue(apiOk([]));

    const { result } = renderHookWithProvider(() => useResolvedDuplicates());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual([]);
  });

  it("useResolveDuplicates posts the resolution and invalidates the lists", async () => {
    resolveMock.mockResolvedValue(
      apiOk({ group_key: GROUP.group_key, action: "remove", resolved_by: "admin", resolved_at: 5 }),
    );
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useResolveDuplicates(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync({ groupKey: GROUP.group_key, action: "remove", itemIds: ["item-2"] });

    expect(resolveMock).toHaveBeenCalledWith({
      group_key: GROUP.group_key,
      action: "remove",
      item_ids: ["item-2"],
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: duplicateKeys.all });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: libraryKeys.all });
    expect(invalidateSpy).toHaveBeenCalledWith({
      queryKey: ["items", "item-2"],
      exact: true,
    });
  });

  it("useUndoDuplicateResolution posts the undo", async () => {
    undoMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useUndoDuplicateResolution(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync(GROUP.group_key);

    expect(undoMock).toHaveBeenCalledWith({ group_key: GROUP.group_key });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: duplicateKeys.all });
  });

  it("useResolveDuplicates surfaces a rejected resolve", async () => {
    resolveMock.mockResolvedValue({
      data: undefined,
      error: { code: "invalid_field_value", message: "bad action" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => useResolveDuplicates());
    await expect(
      result.current.mutateAsync({ groupKey: GROUP.group_key, action: "acknowledge", itemIds: [] }),
    ).rejects.toMatchObject({ code: "invalid_field_value" });
  });
});
