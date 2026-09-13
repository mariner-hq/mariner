import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { makePartyDetail, makeUser } from "@/test/factories";
import { PartyLobbyPage } from "@/features/party/PartyLobbyPage";
import { strings } from "@/lib/strings";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const api = createClientMocksFromRef(clientRef);

const partyDetail = () => makePartyDetail();

/** Real router (no `useNavigate` mock) so the leave and the resulting route
 *  are exercised end to end. */
function renderLobby() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const partyRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/party/$id",
    component: PartyLobbyPage,
  });
  const itemRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/item/$id",
    component: () => <p>item page stub</p>,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      authGuardRoute.addChildren([shellRoute.addChildren([partyRoute, itemRoute])]),
    ]),
    history: createMemoryHistory({ initialEntries: ["/party/p-1"] }),
    defaultNotFoundComponent: () => null,
  });
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  api("auth.me.get").mockResolvedValue(apiOk(makeUser({ id: "u-1", display_name: "Alice" })));
  api("party.parties.getById.get").mockResolvedValue(apiOk(partyDetail()));
  api("party.parties.leave.post").mockResolvedValue(apiOk(undefined));
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("PartyLobbyPage leave", () => {
  it("leaves for the item page — no confirm, no dead room", async () => {
    renderLobby();
    await screen.findByText("The Silent Void");

    fireEvent.click(screen.getByRole("button", { name: strings.party.leave }));

    expect(await screen.findByText("item page stub")).toBeInTheDocument();
    expect(screen.queryByText(strings.party.leaveConfirmTitle)).not.toBeInTheDocument();
  });

  it("still leaves when the departure POST fails (best-effort departure)", async () => {
    api("party.parties.leave.post").mockRejectedValue(new Error("offline"));
    renderLobby();
    await screen.findByText("The Silent Void");

    fireEvent.click(screen.getByRole("button", { name: strings.party.leave }));

    expect(await screen.findByText("item page stub")).toBeInTheDocument();
  });
});
