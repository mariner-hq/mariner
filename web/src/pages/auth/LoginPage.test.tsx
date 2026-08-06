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
import { LoginPage } from "@/pages/auth/LoginPage";

// No network: the page's auth hooks are replaced so /auth/me never fires.
vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: () => ({ data: undefined, error: undefined, isLoading: false }),
  useLogin: () => ({ mutateAsync: vi.fn(), isPending: false, error: null }),
}));

function renderLoginPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const loginRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/login",
    component: LoginPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([loginRoute]),
    history: createMemoryHistory({ initialEntries: ["/login"] }),
  });
  const queryClient = new QueryClient();
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("LoginPage", () => {
  it("renders username, password, and submit controls", async () => {
    renderLoginPage();

    expect(await screen.findByLabelText("Username or Email")).toBeInTheDocument();
    expect(await screen.findByLabelText("Password")).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Sign In" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Sign in with SSO" })).toBeInTheDocument();
  });
});
