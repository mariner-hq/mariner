import { describe, expect, it } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminUsersPage } from "@/pages/admin/AdminUsersPage";
import { renderWithProvider } from "@/test/render-page";

function renderAdminUsers() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const usersRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/users", component: AdminUsersPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([usersRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/users"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminUsersPage", () => {
  it("lists users with their roles", async () => {
    renderAdminUsers();

    expect(await screen.findByText("Alice")).toBeInTheDocument();
    expect(screen.getByText("@alice")).toBeInTheDocument();
    expect(screen.getAllByText("Admin").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Standard").length).toBeGreaterThan(0);
  });

  it("opens the add-user dialog", async () => {
    renderAdminUsers();

    fireEvent.click(await screen.findByRole("button", { name: "Add user" }));
    expect(screen.getByText("Add a user")).toBeInTheDocument();
  });
});
