import { describe, expect, it } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminSharesPage } from "@/pages/admin/AdminSharesPage";
import { renderWithProvider } from "@/test/render-page";

function renderShares() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const sharesRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/shares", component: AdminSharesPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([sharesRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/shares"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminSharesPage", () => {
  it("lists share tokens with their statuses", async () => {
    renderShares();

    expect(await screen.findByText("2 Active Links")).toBeInTheDocument();
    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("Revoked")).toBeInTheDocument();
  });

  it("opens the create-share dialog", async () => {
    renderShares();

    fireEvent.click(await screen.findByRole("button", { name: "Share with a guest" }));
    expect(screen.getByText("Link Expiry")).toBeInTheDocument();
  });
});
