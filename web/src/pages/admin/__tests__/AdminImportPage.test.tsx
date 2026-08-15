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
import { AdminImportPage } from "@/pages/admin/AdminImportPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminImport() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const importRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/import", component: AdminImportPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([importRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/import"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminImportPage", () => {
  it("shows the deferral panel instead of a fake wizard", async () => {
    renderAdminImport();

    expect(await screen.findByRole("heading", { name: strings.admin.import.title })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.comingSoon.title })).toBeInTheDocument();
    expect(screen.getByText(`${strings.admin.comingSoon.body} (MAR-061)`)).toBeInTheDocument();
    expect(screen.queryByText(strings.admin.import.plex)).not.toBeInTheDocument();
  });
});
