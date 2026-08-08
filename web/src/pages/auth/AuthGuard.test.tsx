import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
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
import { strings } from "@/lib/strings";

vi.mock("@/lib/client", () => ({
  client: {
    libraries: {
      list: { get: vi.fn() },
      items: { get: vi.fn() },
    },
    playback: { continue_watching: { get: vi.fn() } },
    favorites: { list: { get: vi.fn() } },
  },
}));

import { client } from "@/lib/client";
import { apiOk } from "@/test/api";

const listGetMock = vi.mocked(client.libraries.list.get);
const itemsGetMock = vi.mocked(client.libraries.items.get);
const continueWatchingMock = vi.mocked(client.playback.continue_watching.get);
const favoritesMock = vi.mocked(client.favorites.list.get);

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
  useLogin: () => ({ mutateAsync: vi.fn(), isPending: false, error: null }),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
  useRegistrationOpen: () => ({ data: false, error: undefined, isLoading: false }),
}));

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
    currentUserMock.mockReturnValue({
      data: { id: "u1", username: "alice", display_name: "Alice", is_admin: true },
      error: undefined,
      isLoading: false,
    } as unknown as ReturnType<typeof useCurrentUser>);

    listGetMock.mockResolvedValue(
      apiOk([
        {
          id: "lib-1",
          name: "Movies",
          type: "movie",
          path: "/media/movies",
          last_scan_at: null,
          scan_status: "idle",
          item_count: 1,
          created_at: 0,
          updated_at: 0,
        },
      ]),
    );
    itemsGetMock.mockResolvedValue(
      apiOk({
        items: [
          {
            id: "i1",
            library_id: "lib-1",
            path: "/media/movies/movie.mkv",
            title: "The Silent Void",
            updated_at: 10,
            size: 1,
            mtime: 0,
            missing_since: null,
            created_at: 0,
            has_overrides: false,
            genres: [],
            cast: [],
            crew: [],
            favorited: false,
          },
        ],
        total: 1,
        offset: 0,
        limit: 8,
      }),
    );
    continueWatchingMock.mockResolvedValue(apiOk([]));
    favoritesMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20 }));

    renderApp();

    expect(await screen.findByText("Welcome, Alice")).toBeInTheDocument();
  });

  it("redirects to /login when the session is missing (401)", async () => {
    currentUserMock.mockReturnValue({
      data: undefined,
      error: { code: "unauthorized", message: "no session" },
      isLoading: false,
    } as unknown as ReturnType<typeof useCurrentUser>);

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
