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
import { SettingsPage } from "@/pages/admin/SettingsPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderSettings() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const settingsRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/settings", component: SettingsPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([settingsRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/settings"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("SettingsPage", () => {
  it("renders the settings hub with its title and tabs", async () => {
    renderSettings();

    expect(await screen.findByRole("heading", { name: strings.settings.title })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.settings.general })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.settings.save })).toBeInTheDocument();
  });
});
