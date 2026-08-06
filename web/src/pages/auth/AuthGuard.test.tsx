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
import { AuthGuard } from "@/pages/auth/AuthGuard";
import { HomePage } from "@/pages/shell/HomePage";
import { LoginPage } from "@/pages/auth/LoginPage";

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
  useLogin: () => ({ mutateAsync: vi.fn(), isPending: false, error: null }),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
}));

// These tests exercise the real session gate — demo mode is off.
vi.mock("@/lib/demo-mode", () => ({ DEMO_MODE: false }));

import { useCurrentUser } from "@/hooks/use-auth";

const currentUserMock = vi.mocked(useCurrentUser);

function renderApp() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({
    getParentRoute: () => rootRoute,
    id: "auth-guard",
    component: AuthGuard,
  });
  const homeRoute = createRoute({
    getParentRoute: () => authGuardRoute,
    path: "/",
    component: HomePage,
  });
  const loginRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "login",
    component: LoginPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([homeRoute]), loginRoute]),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("AuthGuard", () => {
  it("renders the protected content for an authenticated session", async () => {
    currentUserMock.mockReturnValue({
      data: { id: "u1", username: "alice", display_name: "Alice" },
      error: undefined,
      isLoading: false,
    } as unknown as ReturnType<typeof useCurrentUser>);

    renderApp();

    expect(await screen.findByText("Welcome, Alice")).toBeInTheDocument();
  });

  it("redirects to /login when the session is missing (401)", async () => {
    currentUserMock.mockReturnValue({
      data: undefined,
      error: { code: "unauthorized", message: "no session" },
      isLoading: false,
    } as unknown as ReturnType<typeof useCurrentUser>);

    renderApp();

    // The guard's redirect effect navigates to the login route.
    expect(await screen.findByRole("button", { name: "Sign In" })).toBeInTheDocument();
  });
});
