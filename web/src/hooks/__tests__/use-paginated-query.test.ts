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

    // A refetch (window focus after the staleTime, retries) hands
    // `query.data` a new reference — the append effect must not re-append
    // the already-loaded page.
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: [...KEY, 2] });
    });

    expect(result.current.items).toEqual(["a", "b", "c", "d"]);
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

    // An item was added to the collection elsewhere — page 0's refetch is
    // the fresh truth and must replace the stale list, not be discarded.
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
