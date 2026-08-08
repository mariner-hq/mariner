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
import { ForbiddenPage } from "../ForbiddenPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

// The page renders `BackHomeLink` (a router `Link`), which needs router context.
function renderForbiddenPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const forbiddenRoute = createRoute({ getParentRoute: () => rootRoute, path: "/403", component: ForbiddenPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([forbiddenRoute]),
    history: createMemoryHistory({ initialEntries: ["/403"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("ForbiddenPage", () => {
  it("renders the 403 page with its title", async () => {
    renderForbiddenPage();

    expect(await screen.findByRole("heading", { name: strings.errorPages.forbiddenTitle })).toBeInTheDocument();
  });
});
