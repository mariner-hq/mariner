import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { ShellNavStrip } from "@/components/shell/ShellNavStrip";
import { strings } from "@/lib/strings";

function renderStrip({
  variant = "top",
  isAdmin = false,
  path = "/",
}: {
  variant?: "top" | "tiles";
  isAdmin?: boolean;
  path?: string;
} = {}) {
  const rootRoute = createRootRoute({
    component: () => (
      <>
        <ShellNavStrip variant={variant} isAdmin={isAdmin} />
        <Outlet />
      </>
    ),
  });
  const homeRoute = createRoute({ getParentRoute: () => rootRoute, path: "/", component: Outlet });
  const catchAll = createRoute({
    getParentRoute: () => rootRoute,
    path: "/$",
    component: Outlet,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([homeRoute, catchAll]),
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  return render(<RouterProvider router={router} />);
}

describe("ShellNavStrip", () => {
  it("renders every primary destination for the top variant", async () => {
    renderStrip({ variant: "top" });

    expect(await screen.findByText(strings.shell.nav.home)).toBeInTheDocument();
    expect(screen.getByText(strings.shell.nav.libraries)).toBeInTheDocument();
    expect(screen.getByText(strings.shell.nav.genres)).toBeInTheDocument();
    expect(screen.getByText(strings.shell.nav.collections)).toBeInTheDocument();
    expect(screen.getByText(strings.shell.nav.favorites)).toBeInTheDocument();
    expect(screen.getByText(strings.shell.nav.people)).toBeInTheDocument();
    expect(screen.getByText(strings.downloads.title)).toBeInTheDocument();
  });

  it("marks the active destination for the current route", async () => {
    renderStrip({ variant: "top", path: "/library" });

    const link = await screen.findByRole("link", { name: strings.shell.nav.libraries });
    expect(link).toHaveAttribute("aria-current", "page");
  });

  it("appends the admin destination only for admins", async () => {
    const { unmount } = renderStrip({ variant: "tiles", isAdmin: false });
    expect(await screen.findByText(strings.shell.nav.home)).toBeInTheDocument();
    expect(screen.queryByText(strings.shell.nav.admin)).not.toBeInTheDocument();
    unmount();

    renderStrip({ variant: "tiles", isAdmin: true });
    expect(await screen.findByText(strings.shell.nav.admin)).toBeInTheDocument();
  });
});
