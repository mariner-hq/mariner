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
import { DonatePage } from "../DonatePage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

// The page renders a `Link` (return home), which needs router context.
function renderDonatePage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const donateRoute = createRoute({ getParentRoute: () => rootRoute, path: "/donate", component: DonatePage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([donateRoute]),
    history: createMemoryHistory({ initialEntries: ["/donate"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("DonatePage", () => {
  it("renders the support page with its title", async () => {
    renderDonatePage();

    expect(await screen.findByRole("heading", { name: strings.support.title })).toBeInTheDocument();
    expect(screen.getByText(strings.support.star)).toBeVisible();
    expect(screen.getByText(strings.support.sponsor)).toBeVisible();
  });
});
