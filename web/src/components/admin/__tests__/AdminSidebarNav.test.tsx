import { describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminSidebarNav } from "@/components/admin/AdminSidebarNav";
import { usePendingRequestCount } from "@/features/requests/hooks/use-admin-requests";
import { strings } from "@/lib/strings";

vi.mock("@/features/requests/hooks/use-admin-requests", () => ({
  usePendingRequestCount: vi.fn(() => ({ data: 0 })),
}));

function renderAdminSidebarNav(initialEntries = ["/admin"]) {
  const rootRoute = createRootRoute({ component: Outlet });
  // /admin is the layout so the nav stays mounted on child routes too.
  const adminLayoutRoute = createRoute({ getParentRoute: () => rootRoute, path: "/admin", component: AdminSidebarNav });
  const usersRoute = createRoute({ getParentRoute: () => adminLayoutRoute, path: "/admin/users", component: Outlet });
  const router = createRouter({
    routeTree: rootRoute.addChildren([adminLayoutRoute.addChildren([usersRoute])]),
    history: createMemoryHistory({ initialEntries }),
  });
  return render(<RouterProvider router={router} />);
}

describe("AdminSidebarNav", () => {
  it("renders the overview entry and every grouped admin section", async () => {
    renderAdminSidebarNav();

    // The router renders the matched route asynchronously — await the first
    // element before the sync queries (same pattern as AdminNav.test).
    expect(await screen.findByText(strings.admin.nav.overview)).toBeInTheDocument();
    for (const group of [
      strings.admin.navGroups.management,
      strings.admin.navGroups.content,
      strings.admin.navGroups.access,
      strings.admin.navGroups.system,
    ]) {
      expect(screen.getByText(group)).toBeInTheDocument();
    }
    // Spot-check one item per group, including the settings tab.
    expect(screen.getByText(strings.admin.nav.users)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.nav.storage)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.webhooks)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.title)).toBeInTheDocument();
  });

  it("marks the overview entry active only on the exact /admin route", async () => {
    renderAdminSidebarNav(["/admin/users"]);

    expect(await screen.findByRole("link", { name: strings.admin.nav.overview })).not.toHaveAttribute("aria-current");
    expect(screen.getByRole("link", { name: strings.admin.nav.users })).toHaveAttribute("aria-current", "page");
  });

  it("shows the pending request count on the Requests entry", async () => {
    vi.mocked(usePendingRequestCount).mockReturnValue({ data: 3 } as never);
    renderAdminSidebarNav();

    const link = await screen.findByRole("link", {
      name: `${strings.admin.nav.requests} (3)`,
    });
    expect(within(link).getByText("3")).toBeInTheDocument();
    vi.mocked(usePendingRequestCount).mockReturnValue({ data: 0 } as never);
  });
});
