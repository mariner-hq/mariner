import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminNav } from "@/components/admin/admin-nav";

function renderAdminNav() {
  const rootRoute = createRootRoute({ component: Outlet });
  const adminRoute = createRoute({ getParentRoute: () => rootRoute, path: "/admin", component: AdminNav });
  const router = createRouter({
    routeTree: rootRoute.addChildren([adminRoute]),
    history: createMemoryHistory({ initialEntries: ["/admin"] }),
  });
  return render(<RouterProvider router={router} />);
}

describe("AdminNav", () => {
  it("renders the admin section links", async () => {
    renderAdminNav();

    expect(await screen.findByText("Users")).toBeInTheDocument();
    expect(screen.getByText("Libraries")).toBeInTheDocument();
    expect(screen.getByText("Storage")).toBeInTheDocument();
    expect(screen.getByText("Settings")).toBeInTheDocument();
  });
});
