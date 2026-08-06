import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AppShell } from "@/components/shell/app-shell";

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: () => ({
    data: { id: "u1", username: "alice", display_name: "Alice", is_admin: true },
    error: undefined,
    isLoading: false,
  }),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
}));

function renderAppShell() {
  const rootRoute = createRootRoute({ component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => rootRoute, id: "shell", component: AppShell });
  const homeRoute = createRoute({ getParentRoute: () => shellRoute, path: "/", component: Outlet });
  const fallbackRoute = createRoute({ getParentRoute: () => shellRoute, path: "/$", component: Outlet });
  const router = createRouter({
    routeTree: rootRoute.addChildren([shellRoute.addChildren([homeRoute, fallbackRoute])]),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("AppShell", () => {
  it("renders the rail navigation and profile", async () => {
    renderAppShell();

    expect(await screen.findByText("Downloads")).toBeInTheDocument();
    // Rail + mobile bottom nav both render the section labels.
    expect(screen.getAllByText("Libraries").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Favorites").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Admin").length).toBeGreaterThan(0);
  });
});
