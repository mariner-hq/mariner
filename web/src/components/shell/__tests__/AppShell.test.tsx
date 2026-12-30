import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AppShell } from "@/components/shell/AppShell";
import { AuthGuard } from "@/pages/auth/AuthGuard";
import { ThemeProvider } from "@/features/theming/ThemeProvider";
import { resolveTheme } from "@/features/theming/lib/resolve";
import { strings } from "@/lib/strings";
import { useCurrentUser } from "@/hooks/use-auth";
import type * as AuthHooks from "@/hooks/use-auth";
import { client } from "@/lib/client";
import { assignDocument } from "@/lib/navigation";
import { authSession } from "@/test/mocks/auth";
import { FakeEventSource } from "@/test/mocks/event-source";
import { FakeLocalStorage } from "@/test/mocks";

vi.mock("@/lib/navigation", () => ({ assignDocument: vi.fn() }));
vi.mock("@/hooks/use-auth", async (importOriginal) => ({
  ...await importOriginal<typeof AuthHooks>(),
  useCurrentUser: vi.fn(),
}));

function renderAppShell(initialEntry = "/", rail = false) {
  const theme = resolveTheme({ schema: 1, id: "test", name: "Test", tokens: {} });
  const rootRoute = createRootRoute({ component: AuthGuard });
  const playerRoute = createRoute({ getParentRoute: () => rootRoute, path: "/player/$id", component: () => <div>Playback</div> });
  const shellRoute = createRoute({ getParentRoute: () => rootRoute, id: "shell", component: AppShell });
  const homeRoute = createRoute({ getParentRoute: () => shellRoute, path: "/", component: Outlet });
  const adminRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin", component: Outlet });
  const searchRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/search",
    validateSearch: (search: Record<string, unknown>) => ({
      q: typeof search.q === "string" ? search.q : "",
      filter: typeof search.filter === "string" ? search.filter : "all",
    }),
    component: function SearchStub() {
      const { q } = searchRoute.useSearch();
      return <p data-testid="search-query">{q}</p>;
    },
  });
  const fallbackRoute = createRoute({ getParentRoute: () => shellRoute, path: "/$", component: Outlet });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      playerRoute,
      shellRoute.addChildren([homeRoute, adminRoute, searchRoute, fallbackRoute]),
    ]),
    history: createMemoryHistory({ initialEntries: [initialEntry] }),
  });
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const view = render(
    <QueryClientProvider client={queryClient}>
      <ThemeProvider theme={rail ? { ...theme, layout: { ...theme.layout, nav: "rail" } } : null}>
        <RouterProvider router={router} />
      </ThemeProvider>
    </QueryClientProvider>,
  );
  return { ...view, router };
}

describe("AppShell", () => {
  beforeEach(() => {
    vi.mocked(assignDocument).mockClear();
    // Rail preference persists to localStorage — reset so a collapse can't
    // leak between tests.
    FakeLocalStorage.reset();
    vi.stubGlobal("localStorage", FakeLocalStorage);
    // The shell subscribes to the global feed for party presence — jsdom has
    // no EventSource.
    FakeEventSource.instances = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.mocked(useCurrentUser).mockReturnValue(authSession({ username: "alice", display_name: "Alice" }) as never);
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it.each([200, 401, 500])("keeps sign-out feedback after leaving the shell (%i)", async (status) => {
    let finish: () => void = () => { throw new Error("Sign-out did not start"); };
    const logout = vi.spyOn(client.auth.logout, "post").mockImplementationOnce(() =>
      new Promise((resolve) => {
        finish = () => resolve({ response: new Response(null, { status }), data: undefined });
      }),
    );
    const view = renderAppShell();
    fireEvent.click(await screen.findByRole("button", { name: strings.shell.profile.menuLabel }));
    fireEvent.click(await screen.findByRole("menuitem", { name: strings.shell.profile.signOut }));
    await waitFor(() => expect(logout).toHaveBeenCalledOnce());
    await act(() => view.router.navigate({ to: "/player/$id", params: { id: "item-1" } }));
    expect(await screen.findByText("Playback")).toBeVisible();
    expect(screen.queryByRole("button", { name: strings.shell.profile.menuLabel })).toBeNull();
    expect(assignDocument).not.toHaveBeenCalled();
    finish();
    if (status === 500) {
      expect(await screen.findByRole("alert")).toHaveTextContent(strings.auth.logoutUnconfirmed);
      expect(assignDocument).not.toHaveBeenCalled();
      logout.mockResolvedValueOnce({ response: new Response(), data: undefined });
      fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    }
    await waitFor(() => expect(assignDocument).toHaveBeenCalledWith(status === 401 ? "/login?reason=expired" : "/login"));
    expect(assignDocument).toHaveBeenCalledOnce();
  });

  it("offers a sign-out retry without navigating until the server confirms", async () => {
    const logout = vi.spyOn(client.auth.logout, "post")
      .mockResolvedValueOnce({ response: new Response(null, { status: 500 }), error: undefined })
      .mockResolvedValueOnce({ response: new Response(), data: undefined });
    renderAppShell();
    fireEvent.click(await screen.findByRole("button", { name: strings.shell.profile.menuLabel }));
    fireEvent.click(await screen.findByRole("menuitem", { name: strings.shell.profile.signOut }));
    expect(await screen.findByRole("alert")).toHaveTextContent(strings.auth.logoutUnconfirmed);
    expect(assignDocument).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    await waitFor(() => expect(assignDocument).toHaveBeenCalledWith("/login"));
    expect(logout).toHaveBeenCalledTimes(2);
  });

  it("renders the rail navigation and profile", async () => {
    renderAppShell("/", true);

    expect(await screen.findByText("Downloads")).toBeInTheDocument();
    // Rail + mobile bottom nav both render the section labels.
    expect(screen.getAllByText("Libraries").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Favorites").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Admin").length).toBeGreaterThan(0);
  });

  it("keeps top navigation restricted for kids without a boot payload", async () => {
    vi.mocked(useCurrentUser).mockReturnValue(
      authSession({ username: "kid", display_name: "Kid", kind: "kid" }) as never,
    );
    renderAppShell();

    expect(await screen.findByText(strings.libraryTypes.movie)).toBeInTheDocument();
    expect(screen.queryByText(strings.downloads.title)).not.toBeInTheDocument();
    expect(document.documentElement.dataset.nav).toBe("top");
  });

  it("swaps the rail to the grouped admin nav while on an admin page", async () => {
    renderAppShell("/admin", true);

    // Grouped admin nav replaces the primary nav on admin routes.
    expect(await screen.findByText(strings.admin.navGroups.library)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.nav.overview)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.navGroups.system)).toBeInTheDocument();
    expect(screen.queryByText(strings.downloads.title)).not.toBeInTheDocument();
    expect(screen.getByText(strings.admin.backToHome)).toBeInTheDocument();
  });

  it("collapses the rail to an icon dock and expands it again", async () => {
    renderAppShell("/", true);

    const toggle = await screen.findByRole("button", { name: strings.shell.collapseSidebar });
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText(strings.downloads.title)).toBeInTheDocument();

    fireEvent.click(toggle);

    expect(screen.queryByText(strings.downloads.title)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.shell.expandSidebar })).toHaveAttribute("aria-expanded", "false");
    expect(FakeLocalStorage.getItem("mariner.shell.rail")).toBe("collapsed");

    fireEvent.click(screen.getByRole("button", { name: strings.shell.expandSidebar }));
    expect(screen.getByRole("button", { name: strings.shell.collapseSidebar })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText(strings.downloads.title)).toBeInTheDocument();
  });

  it("shows the settings shortcut to an admin", async () => {
    renderAppShell();

    expect(await screen.findByRole("link", { name: strings.shell.nav.settings })).toBeInTheDocument();
  });

  it.each(["", "movie", "tv"])("marks only the requested library section current: %s", async (section) => {
    renderAppShell(section ? `/library?section=${section}` : "/library");
    const movies = await screen.findByRole("link", { name: strings.libraryTypes.movie });
    const tv = screen.getByRole("link", { name: strings.libraryTypes.tv });
    expect(movies.getAttribute("aria-current")).toBe(section === "movie" ? "page" : null);
    expect(tv.getAttribute("aria-current")).toBe(section === "tv" ? "page" : null);
  });

  it("keeps Help in the profile menu only", async () => {
    renderAppShell();
    const profile = await screen.findByRole("button", { name: strings.shell.profile.menuLabel });
    expect(screen.queryByRole("button", { name: strings.shell.nav.help })).not.toBeInTheDocument();
    fireEvent.click(profile);
    expect(await screen.findByRole("menuitem", { name: strings.shell.nav.help })).toBeInTheDocument();
  });

  it("replays Help over the current admin page and dismisses in place", async () => {
    renderAppShell("/admin");
    const dock = await screen.findByText(strings.admin.navGroups.library);
    fireEvent.click(screen.getByRole("button", { name: strings.shell.profile.menuLabel }));
    fireEvent.click(await screen.findByRole("menuitem", { name: strings.shell.nav.help }));
    expect(await screen.findByRole("dialog", { name: strings.tour.title })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: strings.tour.next }));
    fireEvent.click(screen.getByRole("button", { name: strings.tour.skip }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(dock).toBeInTheDocument();
  });

  it("hides the settings shortcut from a non-admin", async () => {
    vi.mocked(useCurrentUser).mockReturnValue(
      authSession({ username: "viewer", display_name: "Viewer", is_admin: false }) as never,
    );
    renderAppShell();

    expect(await screen.findByText(strings.downloads.title)).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: strings.shell.nav.settings })).not.toBeInTheDocument();
  });

  it("submits the top-bar search from the magnifier button", async () => {
    renderAppShell();

    const input = await screen.findByRole("searchbox", { name: strings.shell.searchLabel });
    fireEvent.change(input, { target: { value: "dune" } });
    fireEvent.click(screen.getByRole("button", { name: strings.shell.searchLabel }));

    expect(await screen.findByTestId("search-query")).toHaveTextContent("dune");
  });
});
