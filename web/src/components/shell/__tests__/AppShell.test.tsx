import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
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
import { strings } from "@/lib/strings";
import { useCurrentUser } from "@/hooks/use-auth";
import { authSession } from "@/test/mocks/auth";
import { FakeEventSource } from "@/test/mocks/event-source";
import { FakeLocalStorage } from "@/test/mocks";

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
}));

function renderAppShell(initialEntry = "/") {
  const rootRoute = createRootRoute({ component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => rootRoute, id: "shell", component: AppShell });
  const homeRoute = createRoute({ getParentRoute: () => shellRoute, path: "/", component: Outlet });
  const adminRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin", component: Outlet });
  const requestsRoute = createRoute({ getParentRoute: () => shellRoute, path: "/requests", component: Outlet });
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
      shellRoute.addChildren([homeRoute, adminRoute, requestsRoute, searchRoute, fallbackRoute]),
    ]),
    history: createMemoryHistory({ initialEntries: [initialEntry] }),
  });
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

describe("AppShell", () => {
  beforeEach(() => {
    // The rail preference is persisted to localStorage — isolate each test so
    // a collapse in one test can't leak into the next mount.
    FakeLocalStorage.reset();
    vi.stubGlobal("localStorage", FakeLocalStorage);
    // The shell subscribes to the global event feed for party presence
    //  — jsdom has no EventSource.
    FakeEventSource.instances = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    // Default to an admin session; the settings-visibility tests override it.
    vi.mocked(useCurrentUser).mockReturnValue(authSession({ username: "alice", display_name: "Alice" }) as never);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("renders the rail navigation and profile", async () => {
    renderAppShell();

    expect(await screen.findByText("Downloads")).toBeInTheDocument();
    // Rail + mobile bottom nav both render the section labels.
    expect(screen.getAllByText("Libraries").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Favorites").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Admin").length).toBeGreaterThan(0);
  });

  it("shows the request inbox to standard users, not admins", async () => {
    vi.mocked(useCurrentUser).mockReturnValue(
      authSession({ username: "alice", display_name: "Alice", is_admin: false }) as never,
    );
    renderAppShell();

    // Rail + mobile bottom nav both carry the destination.
    expect((await screen.findAllByText(strings.requests.title)).length).toBeGreaterThan(0);
  });

  it("keeps the request inbox out of the admin nav", async () => {
    renderAppShell();

    expect(await screen.findByText("Downloads")).toBeInTheDocument();
    expect(screen.queryByText(strings.requests.title)).not.toBeInTheDocument();
  });

  it("swaps the rail to the grouped admin nav while on an admin page", async () => {
    renderAppShell("/admin");

    // Grouped admin nav replaces the primary nav on admin routes.
    expect(await screen.findByText(strings.admin.navGroups.management)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.nav.overview)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.navGroups.system)).toBeInTheDocument();
    expect(screen.queryByText(strings.downloads.title)).not.toBeInTheDocument();
    // Explicit exit affordance back to the regular app.
    expect(screen.getByText(strings.admin.backToHome)).toBeInTheDocument();
  });

  it("collapses the rail to an icon dock and expands it again", async () => {
    renderAppShell();

    const toggle = await screen.findByRole("button", { name: strings.shell.collapseSidebar });
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText(strings.downloads.title)).toBeInTheDocument();

    fireEvent.click(toggle);

    // Dock: labels leave the DOM, the toggle flips its state, and the choice
    // is persisted for the next visit.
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

  it("shows the help/product-tour control in the top bar", async () => {
    renderAppShell();

    expect(await screen.findByRole("button", { name: strings.shell.nav.help })).toBeInTheDocument();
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
