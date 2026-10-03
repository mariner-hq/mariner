import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from "@tanstack/react-router";
import { fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type * as TanStackRouter from "@tanstack/react-router";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { createNavigateMock } from "@/test/mocks/router";
import { makePartyDetail as partyDetail, makePartySeat as seat, makeUser } from "@/test/factories";
import { partyKeys } from "@/lib/query-keys";
import { PartyLobbyPage } from "@/features/party/PartyLobbyPage";
import { strings } from "@/lib/strings";

const { clientRef } = vi.hoisted(() => ({ clientRef: { current: null as ReturnType<typeof createClientMockShape> | null } }));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const navigate = createNavigateMock();
vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => navigate };
});

function setupApi() {
  const api = createClientMocksFromRef(clientRef);
  api("auth.me.get").mockResolvedValue(apiOk(makeUser({ id: "u-1", display_name: "Alice" })));
  api("party.parties.getById.get").mockResolvedValue(apiOk(partyDetail()));
  api("party.parties.ready.post").mockResolvedValue(
    apiOk(partyDetail({ seats: [seat("u-1", "Alice", true), seat("u-2", "Bob", false)] })),
  );
  api("party.parties.start.post").mockResolvedValue(
    apiOk(
      partyDetail({
        state: "live",
        seats: [seat("u-1", "Alice", true), seat("u-2", "Bob", true)],
        transport: {
          playing: true,
          position_seconds: 0,
          paused_by: null,
          session: { session_id: "party-sess", session_start_seconds: 0, tier_names: ["1080p"] },
        },
      }),
    ),
  );
  api("party.parties.join.post").mockResolvedValue(apiOk(partyDetail()));
  api("party.parties.leave.post").mockResolvedValue(apiOk(undefined));
  return api;
}

function renderLobby(queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })) {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const partyRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/party/$id",
    component: PartyLobbyPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([partyRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/party/p-1"] }),
    defaultNotFoundComponent: () => null,
  });
  return render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  navigate.mockClear();
  // Fresh call counts per test — the client mocks are module-level and
  // setupApi() re-applies their implementations.
  vi.clearAllMocks();
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("PartyLobbyPage", () => {
  it("shows the room and the member's ready toggle; toggling POSTs ready and reflects the echo", async () => {
    const api = setupApi();
    renderLobby();

    expect(await screen.findByText("The Silent Void")).toBeInTheDocument();
    // Two seats, one of them the caller (Alice), plus the ready gate.
    expect(screen.getByText("Alice")).toBeInTheDocument();
    expect(screen.getByText("Bob")).toBeInTheDocument();

    // The CTA is distinct from the seat-status chips; both seats still wait.
    expect(screen.getByRole("button", { name: strings.party.markReady })).toBeInTheDocument();
    expect(screen.getAllByText(strings.party.waiting).length).toBe(2);
    fireEvent.click(screen.getByRole("button", { name: strings.party.markReady }));
    await vi.waitFor(() =>
      expect(api("party.parties.ready.post")).toHaveBeenCalledWith("p-1", { ready: true }),
    );
    // The echoed seat list marks Alice ready ("Ready" chips + the toggle).
    expect(await screen.findByText(strings.party.seatsReady(1, 2))).toBeInTheDocument();
  });

  it("shows each member's profile avatar from the seat's avatar_key", async () => {
    const api = setupApi();
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(
        partyDetail({
          created_by: { user_id: "u-2", display_name: "Bob", avatar_key: "3" },
          seats: [
            { ...seat("u-1", "Alice", false), avatar_key: "7" },
            seat("u-2", "Bob", false),
          ],
        }),
      ),
    );
    renderLobby();

    await screen.findByText("Alice");
    // The chosen profile avatar renders as an image, not initials.
    expect(document.querySelector('img[src="/avatars/7.webp"]')).not.toBeNull();
    expect(document.querySelector('img[src="/avatars/3.webp"]')).not.toBeNull();
  });

  it("requires every seat ready before starting", async () => {
    const api = setupApi();
    renderLobby();
    await screen.findByText("The Silent Void");

    // Alice readies; Bob is still Waiting (the ready echo keeps Bob false) →
    // Start must stay disabled with the waiting hint — a session cannot start
    // until EVERY member has pressed ready (MAR-049).
    fireEvent.click(screen.getByRole("button", { name: strings.party.markReady }));
    await vi.waitFor(() =>
      expect(api("party.parties.ready.post")).toHaveBeenCalledWith("p-1", { ready: true }),
    );
    expect(await screen.findByText(strings.party.seatsReady(1, 2))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.party.start })).toBeDisabled();
    expect(screen.getByText(strings.party.waitingForReady)).toBeInTheDocument();
    expect(api("party.parties.start.post")).not.toHaveBeenCalled();
  });

  it("starts playback once everyone is ready and navigates each member to the player", async () => {
    const api = setupApi();
    // The room echoes BOTH seats ready once the second member has readied.
    api("party.parties.ready.post").mockResolvedValue(
      apiOk(partyDetail({ seats: [seat("u-1", "Alice", true), seat("u-2", "Bob", true)] })),
    );
    renderLobby();
    await screen.findByText("The Silent Void");

    fireEvent.click(screen.getByRole("button", { name: strings.party.markReady }));
    await vi.waitFor(() =>
      expect(api("party.parties.ready.post")).toHaveBeenCalledWith("p-1", { ready: true }),
    );

    // Everyone ready → the hint flips and Start is enabled (≥ 2 seats AND
    // all ready).
    expect(await screen.findByText(strings.party.everyoneReady)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.party.start }));
    await vi.waitFor(() =>
      expect(navigate).toHaveBeenCalledWith({
        to: "/player/$id",
        params: { id: "item-1" },
        search: { party: "p-1" },
      }),
    );
  });

  it("keeps Start disabled with a single seat", async () => {
    const api = setupApi();
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ seats: [seat("u-1", "Alice", false)], created_by: { user_id: "u-1", display_name: "Alice" } })),
    );
    renderLobby();
    await screen.findByText("The Silent Void");

    expect(screen.getByRole("button", { name: strings.party.start })).toBeDisabled();
    expect(screen.getByText(strings.party.waitingForOthers)).toBeInTheDocument();
  });

  it("ignores a departed seat in the Start gate", async () => {
    const api = setupApi();
    // Two present, ready members plus a departed one who never readied — the
    // ghost must not block Start, and is marked Away.
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(
        partyDetail({
          seats: [seat("u-1", "Alice", true), seat("u-2", "Bob", true), seat("u-3", "Carol", false, false)],
        }),
      ),
    );
    renderLobby();
    await screen.findByText("The Silent Void");

    expect(screen.getByRole("button", { name: strings.party.start })).toBeEnabled();
    expect(screen.getByText(strings.party.everyoneReady)).toBeInTheDocument();
    expect(screen.getByText(strings.party.away)).toBeInTheDocument();
  });

  it("a departed seat neither satisfies the gate nor counts toward the two", async () => {
    const api = setupApi();
    // One present (not ready) + one departed (ready): only ONE present seat
    // exists, so Start stays disabled on the "needs someone to join" hint.
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ seats: [seat("u-1", "Alice", false), seat("u-2", "Bob", true, false)] })),
    );
    renderLobby();
    await screen.findByText("The Silent Void");

    expect(screen.getByRole("button", { name: strings.party.start })).toBeDisabled();
    expect(screen.getByText(strings.party.waitingForOthers)).toBeInTheDocument();
  });

  it("shows a non-member the Join affordance; joining a Lobby room lands in the seat stack", async () => {
    const api = setupApi();
    // The caller has no seat in this lobby.
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ seats: [seat("u-2", "Bob", false)], created_by: { user_id: "u-2", display_name: "Bob" } })),
    );
    api("party.parties.join.post").mockResolvedValue(
      apiOk(partyDetail({ seats: [seat("u-1", "Alice", false), seat("u-2", "Bob", false)] })),
    );
    renderLobby();
    await screen.findByText("The Silent Void");

    fireEvent.click(screen.getByRole("button", { name: strings.party.join }));
    expect(await screen.findByText(strings.party.start)).toBeInTheDocument();
    expect(screen.getAllByText("Alice").length).toBeGreaterThan(0);
  });

  it("confirms before joining a Live room, then navigates to the player at the live position", async () => {
    const api = setupApi();
    const live = partyDetail({
      state: "live",
      seats: [seat("u-2", "Bob", true)],
      created_by: { user_id: "u-2", display_name: "Bob" },
      transport: {
        playing: true,
        position_seconds: 40,
        paused_by: null,
        session: { session_id: "party-sess", session_start_seconds: 0, tier_names: ["1080p"] },
      },
    });
    api("party.parties.getById.get").mockResolvedValue(apiOk(live));
    // Joining a Live room returns the live detail WITH the new seat.
    api("party.parties.join.post").mockResolvedValue(
      apiOk({ ...live, seats: [seat("u-1", "Alice", false), seat("u-2", "Bob", true)] }),
    );
    const joinPost = api("party.parties.join.post");
    renderLobby();
    await screen.findByText("The Silent Void");

    fireEvent.click(screen.getByRole("button", { name: strings.party.join }));
    // The confirm dialog appears — nothing POSTed yet.
    expect(screen.getByText(strings.party.alreadyStartedTitle)).toBeInTheDocument();
    expect(joinPost).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: strings.party.joinLive }));
    await vi.waitFor(() =>
      expect(navigate).toHaveBeenCalledWith({
        to: "/player/$id",
        params: { id: "item-1" },
        search: { party: "p-1" },
      }),
    );
  });

  it("leaves the party and returns to the item page", async () => {
    const api = setupApi();
    renderLobby();
    await screen.findByText("The Silent Void");

    fireEvent.click(screen.getByRole("button", { name: strings.party.leave }));
    await vi.waitFor(() => expect(api("party.parties.leave.post")).toHaveBeenCalledWith("p-1"));
    await vi.waitFor(() =>
      expect(navigate).toHaveBeenCalledWith({ to: "/item/$id", params: { id: "item-1" } }),
    );
  });

  it("keeps a member who arrives at an already-live room on the lobby (no auto-punt into the player)", async () => {
    // MAR-049 feedback: clicking a live party in the nav dropdown lands on its
    // lobby — the auto-punt into the full-bleed player is what black-screened
    // the caller. The lobby shows a "Back to watching" hub instead.
    const api = setupApi();
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(
        partyDetail({
          state: "live",
          seats: [seat("u-1", "Alice", true), seat("u-2", "Bob", true)],
          transport: {
            playing: true,
            position_seconds: 40,
            paused_by: null,
            session: { session_id: "party-sess", session_start_seconds: 0, tier_names: ["1080p"] },
          },
        }),
      ),
    );
    renderLobby();
    await screen.findByText("The Silent Void");

    // No auto-punt: the caller stays on the lobby (Alice is already a seat).
    expect(navigate).not.toHaveBeenCalled();
    const backToWatching = screen.getByRole("button", { name: strings.party.backToWatching });

    // The explicit hub action navigates to the player at the live position.
    fireEvent.click(backToWatching);
    await vi.waitFor(() =>
      expect(navigate).toHaveBeenCalledWith({
        to: "/player/$id",
        params: { id: "item-1" },
        search: { party: "p-1" },
      }),
    );
  });

  it("does NOT arm the caller's seat on a live lobby — no room SSE, honest watching count", async () => {
    // MAR-049: presence means watching. A member parked on an already-live
    // lobby has no player open, so the lobby must not open the room SSE (the
    // SSE is what arms the seat server-side — it would keep the member
    // "watching" forever). Bob is in the player (connected); Alice is parked
    // (not connected) → the badge says 1 watching, and no EventSource exists.
    const api = setupApi();
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(
        partyDetail({
          state: "live",
          seats: [
            { user_id: "u-1", display_name: "Alice", ready: true, connected: false },
            { user_id: "u-2", display_name: "Bob", ready: true, connected: true },
          ],
          transport: {
            playing: true,
            position_seconds: 40,
            paused_by: null,
            session: { session_id: "party-sess", session_start_seconds: 0, tier_names: ["1080p"] },
          },
        }),
      ),
    );
    renderLobby();
    await screen.findByText("The Silent Void");

    // The hub still offers the member Back-to-watching (no auto-punt)…
    expect(screen.getByRole("button", { name: strings.party.backToWatching })).toBeInTheDocument();
    // …but their seat is NOT armed: no room SSE opened, and the badge counts
    // only the connected (watching) seat.
    expect(FakeEventSource.instances).toHaveLength(0);
    expect(screen.getByText(strings.party.watching(1))).toBeInTheDocument();
  });

  it("shows the ended state when a cached party's room is gone (404 beats the stale row)", async () => {
    // A user who left the party earlier still has its detail cached from a
    // previous lobby visit. When the room is terminated server-side (the last
    // member leaves), their next lobby visit must show the ended state — not
    // the stale room the cache keeps serving across the failed refetch
    // (MAR-049).
    const api = setupApi();
    api("party.parties.getById.get").mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "party not found" },
      response: new Response(),
    });

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    // The caller's cache holds the party from before it was terminated.
    queryClient.setQueryData(partyKeys.detail("p-1"),
      partyDetail({
        state: "live",
        seats: [seat("u-2", "Bob", true)],
        created_by: { user_id: "u-2", display_name: "Bob" },
      }),
    );

    renderLobby(queryClient);
    // The stale row may paint first, but the mount refetch's 404 must win:
    // the ended/back-to-title view replaces the terminated room.
    expect(await screen.findByRole("button", { name: strings.party.backToItem })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.party.join })).not.toBeInTheDocument();
  });

  it("shows a retryable server error (not the ended screen) when the detail fetch fails transiently, and Retry recovers", async () => {
    // A momentary fetch failure (network blip / 5xx) is NOT "the party
    // ended" — only a definitive 404/403 is. The lobby used to render the
    // terminal ended/back-to-title screen for ANY error, which is the "dead
    // screen after clicking a party row; refreshing fixed it" report: the
    // room was alive, one request had failed. Offer Retry instead; a room
    // that really was torn down 404s on the next attempt and lands in the
    // ended state above.
    const api = setupApi();
    api("party.parties.getById.get")
      .mockResolvedValueOnce({
        data: undefined,
        error: { code: "internal", message: "boom" },
        response: new Response(),
      })
      .mockResolvedValue(apiOk(partyDetail()));

    renderLobby();

    expect(await screen.findByRole("button", { name: strings.errorPages.retry })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.party.backToItem })).not.toBeInTheDocument();
    expect(screen.queryByText(strings.party.partyEnded)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.errorPages.retry }));
    expect(await screen.findByText("The Silent Void")).toBeInTheDocument();
  });
});
