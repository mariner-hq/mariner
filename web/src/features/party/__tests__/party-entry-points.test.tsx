import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type * as TanStackRouter from "@tanstack/react-router";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { createNavigateMock } from "@/test/mocks/router";
import { WatchTogetherButton } from "@/features/party/components/WatchTogetherButton";
import { PartyNavIndicator } from "@/features/party/components/PartyNavIndicator";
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

const party = {
  id: "p-1",
  item_id: "item-1",
  item_title: "The Silent Void",
  poster_url: "/api/v1/items/item-1/images/poster",
  state: "live",
  seat_count: 3,
  created_by_name: "Bob",
};

const partyDetail = {
  id: "p-1",
  item_id: "item-1",
  item_title: "The Silent Void",
  poster_url: "/api/v1/items/item-1/images/poster",
  state: "lobby",
  created_by: { user_id: "u-2", display_name: "Bob" },
  seats: [{ user_id: "u-1", display_name: "Alice", ready: false, connected: true }],
  transport: null,
  duration_seconds: 2_590,
};

function renderUi(ui: React.ReactElement) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>);
}

beforeEach(() => {
  navigate.mockClear();
  vi.clearAllMocks();
});

afterEach(() => {});

describe("WatchTogetherButton", () => {
  it("creates a party when none exists, then navigates to its lobby", async () => {
    const api = createClientMocksFromRef(clientRef);
    api("party.parties.get").mockResolvedValue(apiOk([]));
    api("party.parties.post").mockResolvedValue(apiOk(partyDetail));

    renderUi(<WatchTogetherButton itemId="item-1" />);

    fireEvent.click(await screen.findByRole("button", { name: strings.party.startParty }));
    await waitFor(() => expect(api("party.parties.post")).toHaveBeenCalledWith({ item_id: "item-1" }));
    await waitFor(() =>
      expect(navigate).toHaveBeenCalledWith({ to: "/party/$id", params: { id: "p-1" } }),
    );
  });

  it("shows the live seat count and links to the lobby when a party exists", async () => {
    const api = createClientMocksFromRef(clientRef);
    api("party.parties.get").mockResolvedValue(apiOk([party]));

    renderUi(<WatchTogetherButton itemId="item-1" />);

    fireEvent.click(await screen.findByRole("button", { name: strings.party.joinParty(3) }));
    await waitFor(() =>
      expect(navigate).toHaveBeenCalledWith({ to: "/party/$id", params: { id: "p-1" } }),
    );
    expect(api("party.parties.post")).not.toHaveBeenCalled();
  });
});

describe("PartyNavIndicator", () => {
  it("renders nothing when no party is active", async () => {
    const api = createClientMocksFromRef(clientRef);
    api("party.parties.get").mockResolvedValue(apiOk([]));
    const { container } = renderUi(<PartyNavIndicator />);
    await waitFor(() => expect(api("party.parties.get")).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });

  it("lists active parties by title/state/seats and navigates to the lobby", async () => {
    const api = createClientMocksFromRef(clientRef);
    api("party.parties.get").mockResolvedValue(
      apiOk([
        party,
        { ...party, id: "p-2", item_id: "item-2", item_title: "Second Title", state: "lobby", seat_count: 1 },
      ]),
    );

    renderUi(<PartyNavIndicator />);

    const trigger = await screen.findByRole("button", { name: strings.party.partyActiveLabel });
    fireEvent.click(trigger);
    fireEvent.click(await screen.findByRole("button", { name: /The Silent Void/ }));
    await waitFor(() =>
      expect(navigate).toHaveBeenCalledWith({ to: "/party/$id", params: { id: "p-1" } }),
    );
  });

  it("refetches the visible-party list when the dropdown opens (fresh seat counts)", async () => {
    const api = createClientMocksFromRef(clientRef);
    // The row fetched on mount is a beat stale: it was refetched the moment
    // the room appeared (presence event), before the creator's seat armed —
    // so it shows 0 watching even though the lobby already shows the creator.
    api("party.parties.get")
      .mockResolvedValueOnce(apiOk([{ ...party, state: "lobby", seat_count: 0 }]))
      .mockResolvedValue(apiOk([party]));

    renderUi(<PartyNavIndicator />);
    const trigger = await screen.findByRole("button", { name: strings.party.partyActiveLabel });

    // Opening the dropdown refetches — the row then shows the live count (3),
    // not the stale 0 the user would have seen before the fix.
    fireEvent.click(trigger);
    expect(await screen.findByText("3")).toBeInTheDocument();
    expect(api("party.parties.get")).toHaveBeenCalledTimes(2);
  });
});
