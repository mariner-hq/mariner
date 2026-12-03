import { describe, expect, it } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";

const KEY = ["paginated-regression"] as const;

describe("usePaginatedQuery", () => {
  it("does not duplicate a page when the latest page refetches", async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(QueryClientProvider, { client: queryClient }, children);

    const fetchPage = (offset: number) =>
      Promise.resolve(
        offset === 0 ? { items: ["a", "b"], total: 4, offset, limit: 2 } : { items: ["c", "d"], total: 4, offset, limit: 2 },
      );

    const { result } = renderHook(
      () =>
        usePaginatedQuery<string>({
          queryKey: KEY,
          enabled: true,
          pageSize: 2,
          queryFn: fetchPage,
        }),
      { wrapper },
    );

    await waitFor(() => expect(result.current.items).toEqual(["a", "b"]));

    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toEqual(["a", "b", "c", "d"]));

    // A refetch (window focus after the staleTime, retries) hands `query.data`
    // a new reference — the append effect must not re-append the loaded page.
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: [...KEY, 2] });
    });

    expect(result.current.items).toEqual(["a", "b", "c", "d"]);
  });

  // A warm-cache remount must render the cached items on the FIRST render, or the
  // loading gate flashes an empty grid before the merge effect fills it.
  it("seeds the accumulator from cached page 0 so a remount skips the empty flash", async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(QueryClientProvider, { client: queryClient }, children);

    const fetchPage = (offset: number) =>
      Promise.resolve(
        offset === 0 ? { items: ["a", "b"], total: 2, offset, limit: 2 } : { items: ["c", "d"], total: 4, offset, limit: 2 },
      );
    // A `use*` name so react-hooks/rules-of-hooks accepts the call; mounted
    // twice to prove the warm-cache remount path.
    const usePage = () =>
      usePaginatedQuery<string>({
        queryKey: KEY,
        enabled: true,
        pageSize: 2,
        queryFn: fetchPage,
      });

    const first = renderHook(usePage, { wrapper });
    await waitFor(() => expect(first.result.current.items).toEqual(["a", "b"]));
    first.unmount();

    // Remount with the same key — the lazy initializer must read the warm cache
    // synchronously (no await, no act).
    const second = renderHook(usePage, { wrapper });
    expect(second.result.current.items).toEqual(["a", "b"]);
    expect(second.result.current.isLoading).toBe(false);
  });

  it("replaces page 0 content when its refetch returns a changed set", async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(QueryClientProvider, { client: queryClient }, children);

    let items = ["a", "b"];
    const fetchPage = (offset: number) =>
      Promise.resolve(
        offset === 0 ? { items, total: items.length, offset, limit: 2 } : { items: ["c", "d"], total: 4, offset, limit: 2 },
      );

    const { result } = renderHook(
      () =>
        usePaginatedQuery<string>({
          queryKey: KEY,
          enabled: true,
          pageSize: 2,
          queryFn: fetchPage,
        }),
      { wrapper },
    );

    await waitFor(() => expect(result.current.items).toEqual(["a", "b"]));

    // Page 0's refetch is the fresh truth and must replace the stale list.
    items = ["a", "b", "x"];
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: [...KEY, 0] });
    });

    await waitFor(() => expect(result.current.items).toEqual(["a", "b", "x"]));
  });

  it("replaces an already-appended later page in place on refetch", async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(QueryClientProvider, { client: queryClient }, children);

    let later = ["c", "d"];
    const fetchPage = (offset: number) =>
      Promise.resolve(
        offset === 0 ? { items: ["a", "b"], total: 4, offset, limit: 2 } : { items: later, total: 4, offset, limit: 2 },
      );

    const { result } = renderHook(
      () =>
        usePaginatedQuery<string>({
          queryKey: KEY,
          enabled: true,
          pageSize: 2,
          queryFn: fetchPage,
        }),
      { wrapper },
    );

    await waitFor(() => expect(result.current.items).toEqual(["a", "b"]));
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toEqual(["a", "b", "c", "d"]));

    // A refetch of the loaded page 2 must swap its slice, not duplicate it.
    later = ["c2", "d2"];
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: [...KEY, 2] });
    });

    await waitFor(() => expect(result.current.items).toEqual(["a", "b", "c2", "d2"]));
  });
});
