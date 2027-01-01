import { describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import { renderHookWithProvider } from "@/test/render-page";

const KEY = ["paginated-regression"] as const;

describe("usePaginatedQuery", () => {
  it.each([2, 3])("retries the whole failed refresh with a total of %i", async (total) => {
    let fail = false;
    const fetch = vi.fn(async (offset: number) => {
      if (fail && offset === 1) throw new Error("offline");
      return { offset, total, items: [String(offset)] };
    });
    const { result } = renderHookWithProvider(() => usePaginatedQuery<string>({
      queryKey: KEY, enabled: true, identity: String, queryFn: fetch,
    }));
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toHaveLength(2));
    fail = true;
    await act(async () => { await result.current.refetch(); });
    await waitFor(() => expect(result.current.recovery).toBe("refresh"));
    expect(result.current.items).toEqual(["0", "1"]);
    expect(result.current.showFooter).toBe(true);
    expect(result.current.hasMore).toBe(total > 2);
    fail = false;
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.recovery).toBe(false));
    expect(fetch.mock.calls.map(([offset]) => offset)).toEqual([0, 1, 0, 1, 0, 1]);
    expect(result.current.showFooter).toBe(total > 2);
  });

  it("only indexes new rows on append and rebuilds after a changed prefix", async () => {
    const identity = vi.fn((row: string) => row);
    let first = "a";
    const { result } = renderHookWithProvider(() => usePaginatedQuery<string>({
      queryKey: KEY, enabled: true, identity,
      queryFn: async (offset) => ({ offset, total: 2, items: [offset ? "b" : first] }),
    }));
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    identity.mockClear();
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toEqual(["a", "b"]));
    expect(identity.mock.calls).toEqual([["b"]]);
    first = "c";
    await act(async () => { await result.current.refetch(); });
    await waitFor(() => expect(result.current.items).toEqual(["c", "b"]));
  });

  it("uses has_more for uncounted pages and stops on a full final page", async () => {
    const { result } = renderHookWithProvider(() => usePaginatedQuery<string>({
      queryKey: KEY, enabled: true, identity: String,
      queryFn: async (offset) => ({ offset, items: [String(offset)], has_more: offset === 0 }),
    }));
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toEqual(["0", "1"]));
    expect(result.current.hasMore).toBe(false);
  });

  it("follows a fresh cursor even when overlap exhausts the raw count", async () => {
    const fetch = vi.fn()
      .mockResolvedValueOnce({ offset: 0, items: ["a"], total: 2, next_cursor: "first" })
      .mockResolvedValueOnce({ offset: 0, items: ["a"], total: 2, next_cursor: "second" })
      .mockResolvedValueOnce({ offset: 0, items: ["b"], total: 2 });
    const { result } = renderHookWithProvider(() => usePaginatedQuery<string>({
      queryKey: KEY, enabled: true, identity: String, queryFn: fetch,
    }));
    await waitFor(() => expect(result.current.page?.next_cursor).toBe("first"));
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.page?.next_cursor).toBe("second"));
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toEqual(["a", "b"]));
    expect(result.current.hasMore).toBe(false);
  });

  it("restores every page and trims four rows to three then two on refresh", async () => {
    let tail = ["c", "d"];
    const client = new QueryClient();
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(QueryClientProvider, { client }, children);
    const useList = () => usePaginatedQuery<string>({
      queryKey: KEY,
      enabled: true,
      identity: String,
      queryFn: async (offset) => ({
        offset, total: offset ? 2 + tail.length : 4, items: offset ? tail : ["a", "b"],
      }),
    });
    const first = renderHook(useList, { wrapper });
    await waitFor(() => expect(first.result.current.hasMore).toBe(true));
    act(() => first.result.current.loadMore());
    await waitFor(() => expect(first.result.current.items).toHaveLength(4));
    first.unmount();
    const { result } = renderHook(useList, { wrapper });
    expect(result.current.items).toEqual(["a", "b", "c", "d"]);
    for (tail of [["c"], []]) {
      await act(async () => { await result.current.refetch(); });
      await waitFor(() => expect(result.current.items).toEqual(["a", "b", ...tail]));
      expect(result.current.total).toBe(2 + tail.length);
      expect(result.current.hasMore).toBe(false);
    }
  });

  it("coalesces triggers, keeps items on failure and retries the same cursor", async () => {
    const fetch = vi.fn()
      .mockResolvedValueOnce({ offset: 0, items: ["a"], total: 3, next_cursor: "after-a" })
      .mockRejectedValueOnce(new Error("network"))
      .mockResolvedValueOnce({ offset: 0, items: ["a", "b"], total: 3 });
    const { result } = renderHookWithProvider(() => usePaginatedQuery<string>({
      queryKey: KEY, enabled: true, identity: String, queryFn: fetch,
    }));
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    act(() => {
      result.current.loadMore();
      result.current.loadMore();
    });
    await waitFor(() => expect(result.current.recovery).toBe(true));
    expect(result.current.items).toEqual(["a"]);
    expect(result.current.isError).toBe(false);
    expect(fetch).toHaveBeenCalledTimes(2);
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toEqual(["a", "b"]));
    for (const n of [2, 3]) expect(fetch).toHaveBeenNthCalledWith(n, 1, "after-a", expect.any(AbortSignal));
    expect(result.current.recovery).toBe(false);
  });

  it("stops automatic loading after two pages without growth and escapes a repeated cursor", async () => {
    const fetch = vi.fn(async (offset: number) => ({
      items: ["same"], offset, total: 10, next_cursor: "loop",
    }));
    const { result } = renderHookWithProvider(() => usePaginatedQuery<string>({
      queryKey: KEY, enabled: true, identity: String, queryFn: fetch,
    }));
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    for (const offset of [1, 2]) {
      act(() => result.current.loadMore());
      await waitFor(() => expect(result.current.page?.offset).toBe(offset));
    }
    expect(fetch).toHaveBeenLastCalledWith(2, undefined, expect.any(AbortSignal));
    expect(result.current.items).toEqual(["same"]);
    expect(result.current.recovery).toBe(true);
  });

  it("aborts an obsolete append and ignores its late result after filtering", async () => {
    let finish = () => {};
    const late = new Promise<void>((resolve) => { finish = resolve; });
    let append: AbortSignal | undefined;
    const { result, rerender } = renderHookWithProvider((filter: string) => usePaginatedQuery<string>({
      queryKey: [...KEY, filter], enabled: true, identity: String,
      queryFn: async (offset, _cursor, signal) => {
        if (!offset) return { offset, total: 2, items: [filter] };
        append = signal;
        await late;
        return { offset, total: 2, items: ["obsolete"] };
      },
    }), String("before"));
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    act(() => result.current.loadMore());
    rerender("after");
    await waitFor(() => expect(result.current.items).toEqual(["after"]));
    expect(append?.aborted).toBe(true);
    await act(async () => { finish(); });
    expect(result.current.items).toEqual(["after"]);
  });

  it("stops a stalled append after ten seconds and permits an explicit retry", async () => {
    const expiry = new AbortController();
    const timeout = vi.spyOn(AbortSignal, "timeout").mockReturnValue(expiry.signal);
    try {
      const { result } = renderHookWithProvider(() => usePaginatedQuery<string>({
        queryKey: KEY, enabled: true, identity: String,
        queryFn: async (offset, _cursor, signal) => {
          if (offset) {
            await new Promise<void>((_, reject) => {
              signal.addEventListener("abort", () => reject(new Error("timeout")), { once: true });
            });
          }
          return { offset, total: 3, items: ["first"] };
        },
      }));
      await waitFor(() => expect(result.current.hasMore).toBe(true));
      act(() => result.current.loadMore());
      expect(timeout).toHaveBeenCalledWith(10_000);
      act(() => expiry.abort());
      await waitFor(() => expect(result.current.recovery).toBe(true));
      expect(result.current.items).toEqual(["first"]);
      expect(result.current.hasMore).toBe(true);
    } finally {
      timeout.mockRestore();
    }
  });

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
          identity: (value) => value,
          queryFn: fetchPage,
        }),
      { wrapper },
    );

    await waitFor(() => expect(result.current.items).toEqual(["a", "b"]));

    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toEqual(["a", "b", "c", "d"]));

    // A refresh of the series must not re-append the loaded page.
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: KEY });
    });

    expect(result.current.items).toEqual(["a", "b", "c", "d"]);
  });

  // A warm-cache remount must render the cached items on the FIRST render, or the
  // loading gate flashes an empty grid before the cached page appears.
  it("renders cached page zero synchronously on remount", async () => {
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
        identity: (value) => value,
        queryFn: fetchPage,
      });

    const first = renderHook(usePage, { wrapper });
    await waitFor(() => expect(first.result.current.items).toEqual(["a", "b"]));
    first.unmount();

    // Remount with the same key — the query must read the warm cache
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
          identity: (value) => value,
          queryFn: fetchPage,
        }),
      { wrapper },
    );

    await waitFor(() => expect(result.current.items).toEqual(["a", "b"]));

    // Page 0's refetch is the fresh truth and must replace the stale list.
    items = ["a", "b", "x"];
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: KEY });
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
          identity: (value) => value,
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
      await queryClient.refetchQueries({ queryKey: KEY });
    });

    await waitFor(() => expect(result.current.items).toEqual(["a", "b", "c2", "d2"]));
  });
});
