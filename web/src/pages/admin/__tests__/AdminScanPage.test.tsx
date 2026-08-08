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
import { AdminScanPage } from "@/pages/admin/AdminScanPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminScan() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const scanRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/scan", component: AdminScanPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([scanRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/scan"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminScanPage", () => {
  it("renders the scan dashboard with its title and run action", async () => {
    renderAdminScan();

    // The title appears in the page header and the scan-progress section.
    expect((await screen.findAllByRole("heading", { name: strings.admin.scan.title })).length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: strings.admin.scan.runNow })).toBeInTheDocument();
  });
});
