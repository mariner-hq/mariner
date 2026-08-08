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
import { AdminHealthPage } from "@/pages/admin/AdminHealthPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminHealth() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const healthRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/health", component: AdminHealthPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([healthRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/health"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminHealthPage", () => {
  it("renders the health check page with its title and run action", async () => {
    renderAdminHealth();

    // The title appears in the header and the initial empty-state prompt.
    expect((await screen.findAllByRole("heading", { name: strings.settings.healthTitle })).length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: strings.settings.runCheck })).toBeInTheDocument();
  });
});
