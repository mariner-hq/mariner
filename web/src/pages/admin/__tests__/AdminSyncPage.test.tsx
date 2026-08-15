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
import { AdminSyncPage } from "@/pages/admin/AdminSyncPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminSync() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const syncRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/sync", component: AdminSyncPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([syncRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/sync"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminSyncPage", () => {
  it("shows the deferral panel instead of a fake pair flow", async () => {
    renderAdminSync();

    expect(await screen.findByRole("heading", { name: strings.settings.syncTitle })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.comingSoon.title })).toBeInTheDocument();
    expect(screen.getByText(`${strings.admin.comingSoon.body} (MAR-047)`)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.settings.pair })).not.toBeInTheDocument();
  });
});
