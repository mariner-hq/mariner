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
import { AdminBackupPage } from "@/pages/admin/AdminBackupPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

function renderAdminBackup() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const backupRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/backups", component: AdminBackupPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([backupRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/backups"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminBackupPage", () => {
  it("renders the backup & restore dashboard with its title", async () => {
    renderAdminBackup();

    expect(await screen.findByRole("heading", { name: strings.admin.backups.title })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.backups.createBackup })).toBeInTheDocument();
  });
});
