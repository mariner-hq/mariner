import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";

import { PartyReactionsLayer } from "@/features/player/components/party/PartyReactionsLayer";
import { partyKeys } from "@/lib/query-keys";
import { PARTY_REACTION_VISIBLE_MS } from "@/features/party/lib/party-constants";
import type { PartyChatMessage } from "@/features/party/lib/party-types";

function reaction(id: number): PartyChatMessage {
  return { id, kind: "reaction", user_id: "u-2", display_name: "Bob", body: "🔥" };
}

function renderLayer(queryClient: QueryClient) {
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
  return render(createElement(PartyReactionsLayer, { partyId: "p-1" }), { wrapper });
}

beforeEach(() => {
  vi.useFakeTimers();
  // jsdom has no matchMedia — reduced-motion defaults to off (animate).
  window.matchMedia = vi.fn().mockReturnValue({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  });
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("PartyReactionsLayer", () => {
  it("animates only reactions that arrive after mount (history seeds silent)", async () => {
    const queryClient = new QueryClient();
    // History is already in the ring when the player mounts.
    queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [reaction(1), reaction(2)]);
    const { queryByText } = renderLayer(queryClient);
    // No replay of the room's backlog.
    expect(queryByText("🔥")).not.toBeInTheDocument();

    // A NEW reaction spawns the fly overlay. (React Query batches its
    // observer notification on a timer — flush it under fake timers.)
    await act(async () => {
      queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [
        reaction(1),
        reaction(2),
        reaction(3),
      ]);
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(queryByText("🔥")).toBeInTheDocument();
  });

  it("expires each burst after the float lifetime", async () => {
    const queryClient = new QueryClient();
    const { queryByText } = renderLayer(queryClient);

    await act(async () => {
      queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [reaction(9)]);
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(queryByText("🔥")).toBeInTheDocument();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(PARTY_REACTION_VISIBLE_MS);
    });
    expect(queryByText("🔥")).not.toBeInTheDocument();
  });

  it("renders nothing under prefers-reduced-motion (the chat line remains the record)", async () => {
    window.matchMedia = vi.fn().mockReturnValue({
      matches: true,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    const queryClient = new QueryClient();
    const { queryByText } = renderLayer(queryClient);
    await act(async () => {
      queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [reaction(4)]);
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(queryByText("🔥")).not.toBeInTheDocument();
  });
});
