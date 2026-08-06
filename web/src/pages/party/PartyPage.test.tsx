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
import { PartyPage } from "@/pages/party/PartyPage";
import { renderWithProvider } from "@/test/render-page";

function renderParty() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const partyRoute = createRoute({ getParentRoute: () => shellRoute, path: "/party", component: PartyPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([partyRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/party"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("PartyPage", () => {
  it("shows the ready check, then starts a synced session", async () => {
    renderParty();

    expect(await screen.findByText("Watch Together")).toBeInTheDocument();
    expect(screen.getByText("Blade Runner 2049")).toBeInTheDocument();
    expect(screen.getAllByText("Ready").length).toBeGreaterThan(0);
    expect(screen.getByText("Waiting…")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Start session" }));

    expect(await screen.findByText("3 watching")).toBeInTheDocument();
    expect(screen.getByText("Synced")).toBeInTheDocument();
  });
});
