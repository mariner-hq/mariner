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
import { AdminLibrariesPage } from "@/pages/admin/AdminLibrariesPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminLibraries() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const librariesRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/libraries", component: AdminLibrariesPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([librariesRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/libraries"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminLibrariesPage", () => {
  it("renders the libraries list with its title and add action", async () => {
    renderAdminLibraries();

    expect(await screen.findByRole("heading", { name: strings.admin.nav.libraries })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.libraries.add })).toBeInTheDocument();
  });
});
