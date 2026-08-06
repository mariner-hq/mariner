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
import { AdminStoragePage } from "@/pages/admin/AdminStoragePage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminStorage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const storageRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/storage", component: AdminStoragePage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([storageRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/storage"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminStoragePage", () => {
  it("renders the storage & health dashboard with its title", async () => {
    renderAdminStorage();

    expect(await screen.findByRole("heading", { name: strings.admin.storage.title })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.storage.runCheck })).toBeInTheDocument();
  });
});
