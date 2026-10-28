import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminNav } from "@/components/admin/AdminNav";

vi.mock("@/features/requests/hooks/use-admin-requests", () => ({
  usePendingRequestCount: () => ({ data: 0 }),
}));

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
