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
import { AdminOverviewPage } from "@/pages/admin/AdminOverviewPage";
import { renderWithProvider } from "@/test/render-page";

function renderAdminOverview() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const adminRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin", component: AdminOverviewPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([adminRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminOverviewPage", () => {
  it("renders the management tiles", async () => {
    renderAdminOverview();

    expect(await screen.findByText("Storage & health")).toBeInTheDocument();
    expect(screen.getAllByText("Backups").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Import").length).toBeGreaterThan(0);
    // "Users"/"Libraries" appear in both the tile grid and the sub-nav pills.
    expect(screen.getAllByText("Users").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Libraries").length).toBeGreaterThan(0);
  });
});
