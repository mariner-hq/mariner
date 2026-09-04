import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

import { authSession, noSession } from "@/test/mocks/auth";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeLibrary, makeMovieEntry } from "@/test/factories";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
  useLogin: () => ({ mutateAsync: vi.fn(), isPending: false, error: null }),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
  useRegistrationOpen: () => ({ data: false, error: undefined, isLoading: false }),
}));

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
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";

const mocks = createClientMocks(clientRef.current!);

// The home page renders from one /home feed response.
const homeGetMock = mocks("home.list.get");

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
  return {
    router,
    ...render(
      <QueryClientProvider client={queryClient}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    ),
  };
}

describe("AuthGuard", () => {
  it("renders the protected content for an authenticated session", async () => {
    currentUserMock.mockReturnValue(
      authSession({ username: "alice", display_name: "Alice" }) as never,
    );

    const library = makeLibrary({ name: "Movies", item_count: 1 });
    homeGetMock.mockResolvedValue(
      apiOk({
        libraries: [library],
        // Home's curated surfaces only show presentable content (metadata +
        // art), so the fixture entry carries a poster + backdrop.
        featured: [
          makeMovieEntry({
            id: "i1",
            title: "The Silent Void",
            updated_at: 10,
            poster_url: "https://art.example/i1-poster.jpg",
            backdrop_url: "https://art.example/i1-backdrop.jpg",
          }),
        ],
        continue_watching: [],
        favorites: [],
        recently_added: [],
      }),
    );

    renderApp();

    // Protected content rendered: the home hero (featured content) is up.
    expect(await screen.findByText(strings.home.featured)).toBeInTheDocument();
    expect((await screen.findAllByText("The Silent Void")).length).toBeGreaterThan(0);
  });

  it("redirects to /login when the session is missing (401)", async () => {
    currentUserMock.mockReturnValue(noSession() as never);

    const { router } = renderApp();

    // The guard's redirect effect navigates to the login route. The plain
    // login renders — no session-expired banner, because a missing session is
    // also the normal logged-out baseline (only real mid-session 401s from the
    // API middleware carry reason=expired).
    expect(await screen.findByRole("button", { name: "Sign In" })).toBeInTheDocument();
    expect(screen.queryByText(strings.auth.sessionExpired)).not.toBeInTheDocument();

    // The redirect carries the original target so login can send the user
    // back after signing in (P1.5) — this guard-side construction is covered
    // here; the middleware-side variant lives in lib/api.test.ts.
    await waitFor(() => expect(router.state.location.pathname).toBe("/login"));
    expect(router.state.location.searchStr).toContain("redirect=%2F");
  });
});
