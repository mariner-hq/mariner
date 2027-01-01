import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { listingContext, useListingVisit } from "@/hooks/use-listing-visit";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";

it.each(["filter", "sort"])("resets a repeated %s but restores the prior series on Back", async (field) => {
  const root = createRootRoute({ beforeLoad: listingContext });
  const fetch = vi.fn(async (value: string, offset: number) => ({
    offset, items: [`${value}${offset}`], total: 2,
  }));
  const route = createRoute({
    getParentRoute: () => root, path: "/listing",
    validateSearch: (search) => ({ value: String(search[field]) }),
    component: function Listing() {
      const { value } = route.useSearch();
      const visit = useListingVisit();
      const list = usePaginatedQuery<string>({
        queryKey: [field, value], visit, identity: String, enabled: true,
        queryFn: (offset) => fetch(value, offset),
      });
      return <button onClick={list.loadMore}>{list.items.join(",")}</button>;
    },
  });
  const path = (value: string) => `/listing?${field}=${value}`;
  const history = createMemoryHistory({ initialEntries: [path("A")] });
  const router = createRouter({ routeTree: root.addChildren([route]), history });
  render(<QueryClientProvider client={new QueryClient()}><RouterProvider router={router} /></QueryClientProvider>);
  fireEvent.click(await screen.findByText("A0"));
  await screen.findByText("A0,A1");
  act(() => history.push(path("B")));
  await screen.findByText("B0");
  act(() => history.push(path("A")));
  await screen.findByText("A0");
  act(() => history.back());
  await screen.findByText("B0");
  act(() => history.back());
  await screen.findByText("A0,A1");
  expect(fetch.mock.calls).toEqual([["A", 0], ["A", 1], ["B", 0], ["A", 0]]);
});
