import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

import { authSession } from "@/test/mocks/auth";
import { authKeys } from "@/lib/query-keys";
import type * as AuthHooks from "@/hooks/use-auth";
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

vi.mock("@/hooks/use-auth", async (importOriginal) => ({
  ...await importOriginal<typeof AuthHooks>(),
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

const homeGetMock = mocks("home.list.get");

const me = mocks("auth.me.get");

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
    queryClient,
    ...render(
      <QueryClientProvider client={queryClient}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    ),
  };
}

describe("AuthGuard", () => {
  it("keeps the protected page through a 503 and recovery, then exits on 401", async () => {
    me.mockResolvedValue(apiOk(authSession({ username: "alice", display_name: "Alice" }).data));

    const library = makeLibrary({ name: "Movies", item_count: 1 });
    homeGetMock.mockResolvedValue(
      apiOk({
        libraries: [library],
        // Home's curated surfaces only show presentable content (metadata + art),
        // so the fixture entry carries a poster + backdrop.
        featured: [
          makeMovieEntry({
            id: "i1",
            title: "Example Title",
            updated_at: 10,
            poster_url: "https://art.example/i1-poster.jpg",
            backdrop_url: "https://art.example/i1-backdrop.jpg",
          }),
        ],
        continue_watching: [],
        up_next: [],
        favorites: [],
        recently_added: [],
      }),
    );

    const { queryClient, router } = renderApp();

    const featured = await screen.findByText(strings.home.featured);
    expect((await screen.findAllByText("Example Title")).length).toBeGreaterThan(0);
    me.mockResolvedValueOnce({ response: new Response(null, { status: 503 }) });
    await act(() => queryClient.invalidateQueries({ queryKey: authKeys.me }));
    const retry = await screen.findByRole("button", { name: strings.error.retry });
    expect(screen.getByText(strings.home.featured)).toBe(featured);
    fireEvent.click(retry);
    await waitFor(() => expect(screen.queryByText(strings.auth.sessionUnavailable)).toBeNull());
    expect(screen.getByText(strings.home.featured)).toBe(featured);

    me.mockResolvedValue({ response: new Response(null, { status: 401 }) });
    await act(() => queryClient.invalidateQueries({ queryKey: authKeys.me }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/login"));
    expect(router.state.location.searchStr).toContain("reason=expired");
    expect(featured).not.toBeInTheDocument();
    expect(queryClient.getQueryData(authKeys.me)).toBeFalsy();
  });

  it("blocks protected content on initial network failure and offers retry", async () => {
    me.mockRejectedValueOnce(new TypeError("offline")).mockResolvedValue({ response: new Response(null, { status: 401 }) });
    const { router } = renderApp();
    expect(await screen.findByRole("alert")).toHaveTextContent(strings.auth.sessionUnavailable);
    expect(screen.queryByText(strings.home.featured)).toBeNull();
    expect(router.state.location.pathname).toBe("/");
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/login"));
  });

  it("redirects to /login when the session is missing (401)", async () => {
    me.mockResolvedValue({ response: new Response(null, { status: 401 }) });

    const { router } = renderApp();

    // The guard's redirect effect navigates to the login route. The plain login renders — no
    // session-expired banner, because a missing session is the normal logged-out baseline.
    expect(await screen.findByRole("button", { name: "Sign In" })).toBeInTheDocument();
    expect(screen.queryByText(strings.auth.sessionExpired)).not.toBeInTheDocument();

    // The redirect carries the original target so login can send the user back after signing in;
    // the middleware-side variant lives in lib/api.test.ts.
    await waitFor(() => expect(router.state.location.pathname).toBe("/login"));
    expect(router.state.location.searchStr).toContain("redirect=%2F");
  });
});
