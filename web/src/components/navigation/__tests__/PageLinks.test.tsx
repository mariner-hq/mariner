import { createMemoryHistory, createRootRoute, createRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { PageLinks } from "@/components/navigation/PageLinks";
import { listPageSearch } from "@/lib/list-page";
import { strings } from "@/lib/strings";

it("keeps explicit page navigation in the URL and hides the terminal action", async () => {
  const root = createRootRoute();
  const route = createRoute({
    getParentRoute: () => root,
    path: "/downloads",
    validateSearch: listPageSearch,
    component: function Listing() {
      const { page = 1 } = route.useSearch();
      return <PageLinks to="/downloads" page={page} hasMore={page < 2} />;
    },
  });
  const history = createMemoryHistory({ initialEntries: ["/downloads"] });
  const router = createRouter({ routeTree: root.addChildren([route]), history });
  render(<RouterProvider router={router} />);
  const labels = strings.pagination;
  fireEvent.click(await screen.findByRole("link", { name: labels.nextPage }));
  const back = await screen.findByRole("link", { name: labels.prevPage });
  expect(history.location.href).toBe("/downloads?page=2");
  expect(screen.queryByRole("link", { name: labels.nextPage })).toBeNull();
  fireEvent.click(back);
  await screen.findByRole("link", { name: labels.nextPage });
  expect(history.location.href).toBe("/downloads");
});
