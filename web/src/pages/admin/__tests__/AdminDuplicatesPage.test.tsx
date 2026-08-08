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
import { AdminDuplicatesPage } from "@/pages/admin/AdminDuplicatesPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminDuplicates() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const duplicatesRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/duplicates", component: AdminDuplicatesPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([duplicatesRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/duplicates"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminDuplicatesPage", () => {
  it("renders the duplicate detection page with its title", async () => {
    renderAdminDuplicates();

    expect(await screen.findByRole("heading", { name: strings.admin.duplicates.title })).toBeInTheDocument();
    // One "looks same" banner per duplicate group (mock ships two).
    expect(screen.getAllByText(strings.admin.duplicates.looksSame).length).toBeGreaterThan(0);
  });
});
