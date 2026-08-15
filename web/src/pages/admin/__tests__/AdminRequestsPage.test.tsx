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
import { AdminRequestsPage } from "@/pages/admin/AdminRequestsPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminRequests() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const requestsRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/requests",
    validateSearch: (search: Record<string, unknown>) => ({
      filter: search.filter === "pending" || search.filter === "fulfilled" ? search.filter : "all",
    }),
    component: AdminRequestsPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([requestsRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/requests"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminRequestsPage", () => {
  it("shows the deferral panel instead of a fake inbox", async () => {
    renderAdminRequests();

    expect(await screen.findByRole("heading", { name: strings.guest.inbox })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.admin.comingSoon.title })).toBeInTheDocument();
    expect(screen.getByText(`${strings.admin.comingSoon.body} (MAR-079)`)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.guest.sendRequest })).not.toBeInTheDocument();
  });
});
