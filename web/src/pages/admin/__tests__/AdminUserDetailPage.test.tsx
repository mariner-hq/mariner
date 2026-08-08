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
import { AdminUserDetailPage } from "@/pages/admin/AdminUserDetailPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

// Mirrors the app's route nesting (router.ts) so the page's
// `useParams({ from: "/auth-guard/shell/admin/users/$id" })` resolves.
function renderAdminUserDetail() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const userDetailRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/users/$id",
    component: AdminUserDetailPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([userDetailRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/users/u-admin"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminUserDetailPage", () => {
  it("renders the user profile with the parental-controls tab", async () => {
    renderAdminUserDetail();

    // The heading is the mock user's display name; the default tab is Parental controls.
    expect(await screen.findByRole("heading", { name: "Alice" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.admin.users.parental })).toBeInTheDocument();
  });
});
