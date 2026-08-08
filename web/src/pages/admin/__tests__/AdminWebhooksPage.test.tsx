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
import { AdminWebhooksPage } from "@/pages/admin/AdminWebhooksPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminWebhooks() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const webhooksRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/webhooks", component: AdminWebhooksPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([webhooksRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/webhooks"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminWebhooksPage", () => {
  it("renders the webhooks manager with its title and add action", async () => {
    renderAdminWebhooks();

    expect(await screen.findByRole("heading", { name: strings.settings.webhooksTitle })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.settings.addWebhook })).toBeInTheDocument();
  });
});
