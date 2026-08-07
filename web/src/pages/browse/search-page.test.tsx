import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { SearchPage } from "@/pages/browse/SearchPage";
import { renderWithProvider } from "@/test/render-page";

// Mirrors the app's route nesting (router.ts) so the page's
// `useSearch({ from: "/auth-guard/shell/search" })` resolves.
function renderSearchPage(initialPath: string) {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const searchRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/search",
    validateSearch: (search: Record<string, unknown>) => ({
      q: typeof search.q === "string" ? search.q : "",
      filter: search.filter === "movie" || search.filter === "tv" || search.filter === "music" ? search.filter : "all",
    }),
    component: SearchPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([searchRoute])])]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("SearchPage", () => {
  it("prompts for a query when none is given", async () => {
    renderSearchPage("/search");

    expect(await screen.findByText("Find something to watch")).toBeInTheDocument();
  });

  it("shows matching titles for a query", async () => {
    renderSearchPage("/search?q=void");

    expect(await screen.findByText(/Results for/)).toBeInTheDocument();
    expect(await screen.findByText("The Silent Void")).toBeInTheDocument();
  });

  it("shows the empty state when nothing matches", async () => {
    renderSearchPage("/search?q=zzzz");

    expect(await screen.findByText("No results found")).toBeInTheDocument();
  });
});
