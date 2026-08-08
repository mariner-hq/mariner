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
import { ServerErrorPage } from "../ServerErrorPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

// The page renders `BackHomeLink` (a router `Link`), which needs router context.
function renderServerErrorPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const serverErrorRoute = createRoute({ getParentRoute: () => rootRoute, path: "/500", component: ServerErrorPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([serverErrorRoute]),
    history: createMemoryHistory({ initialEntries: ["/500"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("ServerErrorPage", () => {
  it("renders the 500 page with its title", async () => {
    renderServerErrorPage();

    expect(await screen.findByRole("heading", { name: strings.errorPages.serverTitle })).toBeInTheDocument();
  });
});
