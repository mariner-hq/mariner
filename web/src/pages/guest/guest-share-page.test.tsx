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
import { GuestSharePage } from "@/pages/guest/GuestSharePage";
import { renderWithProvider } from "@/test/render-page";

// Public route — no auth guard involved.
function renderGuestShare(token: string) {
  const rootRoute = createRootRoute({ component: Outlet });
  const shareRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/share/$token",
    component: GuestSharePage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([shareRoute]),
    history: createMemoryHistory({ initialEntries: [`/share/${token}`] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("GuestSharePage", () => {
  it("renders the invitation landing for a valid token", async () => {
    renderGuestShare("demo");

    expect(await screen.findByText("You've been invited")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Browse the library" })).toBeInTheDocument();
  });

  it("shows the expired state for an unknown token", async () => {
    renderGuestShare("deadbeef");

    expect(await screen.findByText("This share link has expired")).toBeInTheDocument();
  });
});
