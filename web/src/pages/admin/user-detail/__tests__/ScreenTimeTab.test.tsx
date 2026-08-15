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
import { ScreenTimeTab } from "../ScreenTimeTab";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderTab() {
  const rootRoute = createRootRoute({ component: Outlet });
  const panelRoute = createRoute({ getParentRoute: () => rootRoute, path: "/screen-time", component: ScreenTimeTab });
  const router = createRouter({
    routeTree: rootRoute.addChildren([panelRoute]),
    history: createMemoryHistory({ initialEntries: ["/screen-time"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("ScreenTimeTab", () => {
  it("renders the MAR-066 coming-soon panel instead of a simulated form", async () => {
    renderTab();

    expect(await screen.findByText(strings.admin.comingSoon.title)).toBeInTheDocument();
    expect(screen.getByText(`${strings.admin.comingSoon.body} (MAR-066)`)).toBeInTheDocument();
  });
});
