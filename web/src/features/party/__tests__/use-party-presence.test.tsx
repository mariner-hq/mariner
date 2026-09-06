import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, waitFor } from "@testing-library/react";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { useActiveParties } from "@/features/party/hooks/use-active-parties";
import { usePartyPresenceSync } from "@/features/party/hooks/use-party-presence";

const { clientRef } = vi.hoisted(() => ({ clientRef: { current: null as ReturnType<typeof createClientMockShape> | null } }));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

function sharedClient() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
  return { queryClient, wrapper };
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("usePartyPresenceSync", () => {
  it("refetches the visible-party list when a party.created or party.ended event arrives", async () => {
    const api = createClientMocksFromRef(clientRef);
    const listGet = api("party.parties.get").mockResolvedValue(apiOk([]));
    const { wrapper } = sharedClient();

    // The list observer (nav indicator / item-page affordance) and the
    // presence listener run together in the shell.
    renderHook(() => {
      usePartyPresenceSync();
      useActiveParties();
    }, { wrapper });

    // One shared global EventSource opened for the presence subscription.
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    expect(FakeEventSource.instances[0].url).toBe("/api/v1/events");
    await waitFor(() => expect(listGet).toHaveBeenCalledTimes(1));

    listGet.mockClear();
    act(() => {
      FakeEventSource.instances[0].emit("party.created", {
        party_id: "p-1",
        item_id: "item-1",
        state: "lobby",
      });
    });

    // A created room must surface near-instantly (no waiting for the poll).
    await waitFor(() => expect(listGet).toHaveBeenCalledTimes(1));

    listGet.mockClear();
    act(() => {
      FakeEventSource.instances[0].emit("party.ended", {
        party_id: "p-1",
        item_id: "item-1",
        state: "lobby",
      });
    });
    await waitFor(() => expect(listGet).toHaveBeenCalledTimes(1));
  });
});
