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
import { AdminDevicesPage } from "@/pages/admin/AdminDevicesPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminDevices() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const devicesRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/devices", component: AdminDevicesPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([devicesRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/devices"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminDevicesPage", () => {
  it("renders the device management page with its title", async () => {
    renderAdminDevices();

    expect(await screen.findByRole("heading", { name: strings.settings.devicesTitle })).toBeInTheDocument();
    expect(screen.getByText("Living Room TV")).toBeInTheDocument();
  });
});
