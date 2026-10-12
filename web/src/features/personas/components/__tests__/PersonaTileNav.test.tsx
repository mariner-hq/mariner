import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { renderWithProvider } from "@/test/render-page";
import { PRIMARY_NAV } from "@/components/shell/ShellNav";
import { PersonaTileNav } from "@/features/personas/components/PersonaTileNav";

const NAV = PRIMARY_NAV.filter((item) => ["/", "/library", "/favorites"].includes(item.to));

function renderNav() {
  const rootRoute = createRootRoute({ component: Outlet });
  const navRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: () => <PersonaTileNav persona="kid" nav={NAV} />,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([navRoute]),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("PersonaTileNav", () => {
  it("renders one large tile per nav destination", async () => {
    renderNav();

    for (const item of NAV) {
      expect(await screen.findByRole("link", { name: item.label })).toBeInTheDocument();
    }
  });
});
