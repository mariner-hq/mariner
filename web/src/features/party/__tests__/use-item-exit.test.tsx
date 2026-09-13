import { describe, expect, it } from "vitest";
import { act, render, screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { useItemExit } from "@/features/party/hooks/use-item-exit";

function renderExit(initialPath = "/") {
  const ref: { current: ReturnType<typeof useItemExit> | null } = { current: null };
  function Harness() {
    ref.current = useItemExit();
    return null;
  }
  const rootRoute = createRootRoute({ component: () => <><Harness /><Outlet /></> });
  const homeRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: () => <p>home stub</p>,
  });
  const itemRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/item/$id",
    component: () => <p>item stub</p>,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([homeRoute, itemRoute]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
    defaultNotFoundComponent: () => null,
  });
  render(<RouterProvider router={router} />);
  return ref;
}

describe("useItemExit", () => {
  it("lands on the played item's page", async () => {
    const ref = renderExit();
    await screen.findByText("home stub");

    act(() => ref.current?.("item-1"));

    expect(await screen.findByText("item stub")).toBeInTheDocument();
  });

  it("falls back to home when the item id is unknown", async () => {
    const ref = renderExit("/item/item-1");
    await screen.findByText("item stub");

    act(() => ref.current?.(null));

    expect(await screen.findByText("home stub")).toBeInTheDocument();
  });
});
