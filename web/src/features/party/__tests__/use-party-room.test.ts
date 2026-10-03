import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, waitFor } from "@testing-library/react";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import type { components } from "@/types/api";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { makePartySeat, makeUser } from "@/test/factories";
import { usePartyRoom, classifyPartyDetailError, appendPartyChat } from "@/features/party/hooks/use-party-room";
import { partyKeys } from "@/lib/query-keys";
import { PARTY_CHAT_CACHE_MAX } from "@/features/party/lib/party-constants";
import type { PartyChatMessage } from "@/features/party/lib/party-types";

type PartyDetail = components["schemas"]["PartyDetailResponse"];

const { clientRef } = vi.hoisted(() => ({ clientRef: { current: null as ReturnType<typeof createClientMockShape> | null } }));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

/** Room-channel sees unarmed seats (ready but not connected). */
const seat = (userId: string, name: string) => makePartySeat(userId, name, true, false);

function partyDetail(overrides: Partial<PartyDetail> = {}): PartyDetail {
  return {
    id: "p-1",
    item_id: "item-1",
    item_title: "Test Movie",
    poster_url: "/api/v1/items/item-1/images/poster",
    state: "live",
    created_by: { user_id: "u-1", display_name: "Alice" },
    seats: [seat("u-1", "Alice"), seat("u-2", "Bob")],
    transport: {
      playing: true,
      position_seconds: 0,
      paused_by: null,
      session: { session_id: "party-sess", session_start_seconds: 0, tier_names: ["1080p"] },
    },
    duration_seconds: 2_590,
    recent_chat: [],
    ...overrides,
  };
}

function sharedClient() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
  return { queryClient, wrapper };
}

function setupApi() {
  const api = createClientMocksFromRef(clientRef);
  api("auth.me.get").mockResolvedValue(apiOk(makeUser({ id: "u-1", display_name: "Alice" })));
  api("party.parties.getById.get").mockResolvedValue(apiOk(partyDetail()));
  return api;
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

/** Fire the connection-level error handler (the module assigns source.onerror
 *  to fan out to the hook's error observers). */
function fireError() {
  const instance = FakeEventSource.instances[0];
  instance.onerror?.(new Event("error"));
}

function chatMessage(id: number, body = "hi"): PartyChatMessage {
  return { id, kind: "text", user_id: "u-1", display_name: "Alice", body };
}

describe("appendPartyChat", () => {
  it("appends one message in arrival order", () => {
    expect(appendPartyChat([chatMessage(0)], chatMessage(1)).map((m) => m.id)).toEqual([0, 1]);
    expect(appendPartyChat(undefined, chatMessage(0)).map((m) => m.id)).toEqual([0]);
  });

  it("is bounded by the server ring's depth (a burst cannot grow the cache)", () => {
    const seeded = Array.from({ length: PARTY_CHAT_CACHE_MAX }, (_, i) => chatMessage(i));
    const next = appendPartyChat(seeded, chatMessage(PARTY_CHAT_CACHE_MAX));
    expect(next).toHaveLength(PARTY_CHAT_CACHE_MAX);
    expect(next[0].id).toBe(1); // oldest dropped
    expect(next[next.length - 1].id).toBe(PARTY_CHAT_CACHE_MAX);
  });
});

describe("usePartyRoom chat routing", () => {
  it("routes party.chat events into the chat cache — never the detail row", async () => {
    setupApi();
    const { queryClient, wrapper } = sharedClient();
    const onEvent = vi.fn();
    renderHook(() => usePartyRoom("p-1", onEvent), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    act(() => {
      FakeEventSource.instances[0].emit("party.chat", {
        message: {
          id: 7,
          kind: "reaction",
          user_id: "u-2",
          display_name: "Bob",
          avatar_key: "7",
          body: "🔥",
        },
      });
    });

    await waitFor(() =>
      expect(queryClient.getQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"))).toEqual([
        {
          id: 7,
          kind: "reaction",
          user_id: "u-2",
          display_name: "Bob",
          avatar_key: "7",
          body: "🔥",
        },
      ]),
    );
    // The detail row is untouched by message volume (seats/transport render
    // path must not churn per message).
    const detail = queryClient.getQueryData<PartyDetail>(partyKeys.detail("p-1"));
    expect(detail?.seats).toHaveLength(2);
    expect(detail?.transport?.playing).toBe(true);
    expect(onEvent).toHaveBeenCalledWith(expect.objectContaining({ event: "party.chat" }));
  });

  it("replaces the chat cache from recent_chat on reconnect (no duplicates)", async () => {
    const api = setupApi();
    const { queryClient, wrapper } = sharedClient();
    renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    // Some messages already delivered over the SSE before the blip.
    act(() => {
      FakeEventSource.instances[0].emit("party.chat", { message: chatMessage(0, "before blip") });
    });
    await waitFor(() =>
      expect(queryClient.getQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"))).toHaveLength(1),
    );

    // The reconnect refetch returns the room's full ring — the cache is
    // REPLACED, so the pre-blip message is not duplicated.
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ recent_chat: [chatMessage(0, "before blip"), chatMessage(1, "after")] })),
    );
    act(() => fireError());

    await waitFor(() =>
      expect(queryClient.getQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"))?.map((m) => m.body)).toEqual([
        "before blip",
        "after",
      ]),
    );
  });
});

/** Fire the connection-level open handler (browser fires it on connect). */
function fireOpen() {
  const instance = FakeEventSource.instances[0];
  instance.onopen?.(new Event("open"));
}

describe("classifyPartyDetailError", () => {
  it("treats 404/403 (not_found/forbidden) as definitive — the room or item is gone or unviewable", () => {
    expect(classifyPartyDetailError({ code: "not_found", message: "party not found" })).toBe("gone");
    expect(classifyPartyDetailError({ code: "forbidden", message: "no access" })).toBe("gone");
  });

  it("treats network failures and 5xx as transient — never a reason to evict", () => {
    expect(classifyPartyDetailError(new TypeError("Failed to fetch"))).toBe("transient");
    expect(classifyPartyDetailError({ code: "internal_server_error", message: "boom" })).toBe("transient");
    expect(classifyPartyDetailError({ code: "service_unavailable", message: "busy" })).toBe("transient");
    expect(classifyPartyDetailError(null)).toBe("transient");
  });
});

describe("usePartyRoom", () => {
  it("opens the per-party stream for a member and merges transport events into the detail cache", async () => {
    setupApi();
    const { queryClient, wrapper } = sharedClient();
    const onEvent = vi.fn();
    const { result } = renderHook(() => usePartyRoom("p-1", onEvent), { wrapper });

    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    expect(FakeEventSource.instances[0].url).toBe("/api/v1/parties/p-1/events");
    act(() => fireOpen());
    await waitFor(() => expect(result.current.status).toBe("connected"));

    act(() => {
      FakeEventSource.instances[0].emit("party.transport", {
        transport: {
          playing: false,
          position_seconds: 42,
          paused_by: { user_id: "u-2", display_name: "Bob" },
          session: { session_id: "party-sess", session_start_seconds: 0, tier_names: ["1080p"] },
        },
      });
    });

    await waitFor(() =>
      expect(queryClient.getQueryData<PartyDetail>(partyKeys.detail("p-1"))?.transport?.position_seconds).toBe(42),
    );
    expect(onEvent).toHaveBeenCalledWith(
      expect.objectContaining({ event: "party.transport" }),
    );
  });

  it("merges party.updated seat/state changes into the cache", async () => {
    setupApi();
    const { queryClient, wrapper } = sharedClient();
    renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    act(() => {
      FakeEventSource.instances[0].emit("party.updated", {
        state: "lobby",
        seats: [seat("u-1", "Alice")],
        transport: null,
      });
    });

    await waitFor(() =>
      expect(queryClient.getQueryData<PartyDetail>(partyKeys.detail("p-1"))?.state).toBe("lobby"),
    );
    await waitFor(() =>
      expect(queryClient.getQueryData<PartyDetail>(partyKeys.detail("p-1"))?.seats).toHaveLength(1),
    );
  });

  it("never opens a stream for a non-member (join view only)", async () => {
    const api = setupApi();
    // The caller has no seat in the party.
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ seats: [seat("u-2", "Bob")], created_by: { user_id: "u-2", display_name: "Bob" } })),
    );
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });

    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(0));
    expect(result.current.status).toBe("connecting");
  });

  it("reconciles on the FIRST open — the connect-arm broadcast precedes this subscriber", async () => {
    const api = setupApi();
    const { queryClient, wrapper } = sharedClient();
    const detailGet = api("party.parties.getById.get");
    // Pre-connect snapshot: the caller's seat is not yet connected (the server
    // arms it when the stream opens), and Bob's ready landed while the caller
    // was away.
    detailGet.mockResolvedValue(
      apiOk(
        partyDetail({
          state: "lobby",
          transport: null,
          seats: [
            { ...seat("u-1", "Alice"), ready: false, connected: false },
            { ...seat("u-2", "Bob"), ready: false, connected: true },
          ],
        }),
      ),
    );
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    await waitFor(() =>
      expect(queryClient.getQueryData<PartyDetail>(partyKeys.detail("p-1"))?.seats).toBeDefined(),
    );

    // Post-connect truth: the caller is present and both seats are ready.
    detailGet.mockResolvedValue(
      apiOk(
        partyDetail({
          state: "lobby",
          transport: null,
          seats: [
            { ...seat("u-1", "Alice"), ready: true, connected: true },
            { ...seat("u-2", "Bob"), ready: true, connected: true },
          ],
        }),
      ),
    );
    act(() => fireOpen());

    await waitFor(() => {
      const seats = queryClient.getQueryData<PartyDetail>(partyKeys.detail("p-1"))?.seats;
      expect(seats?.find((s) => s.user_id === "u-1")?.connected).toBe(true);
      expect(seats?.find((s) => s.user_id === "u-2")?.ready).toBe(true);
    });
    expect(result.current.status).toBe("connected");
  });

  it("recovers on reconnect WITHOUT a join POST (refetch only)", async () => {
    const api = setupApi();
    const { wrapper } = sharedClient();
    renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    const detailGet = api("party.parties.getById.get");
    const joinPost = api("party.parties.join.post");
    detailGet.mockClear();

    act(() => fireError()); // transient network blip — seat still present

    // The detail is refetched; the seat is still there → stay connected, and
    // NO join POST (reconnect is the connection itself, not a new seat).
    await waitFor(() => expect(detailGet).toHaveBeenCalled());
    expect(joinPost).not.toHaveBeenCalled();
    expect(FakeEventSource.instances[0].closed).toBe(false);
  });

  it("surfaces eviction when a reconnect finds the caller's seat gone, and stops the stream", async () => {
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    // The seat was swept (grace expiry) while away — the refetch reports it.
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ seats: [seat("u-2", "Bob")] })),
    );

    act(() => fireError());

    await waitFor(() => expect(result.current.status).toBe("evicted"));
    expect(FakeEventSource.instances[0].closed).toBe(true);
  });

  it("re-arms when an evicted member rejoins the SAME room", async () => {
    const api = setupApi();
    const { queryClient, wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    // The seat was swept while away — the refetch reports it and the stream is
    // force-closed (terminal).
    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ seats: [seat("u-2", "Bob")] })),
    );
    act(() => fireError());
    await waitFor(() => expect(result.current.status).toBe("evicted"));

    // The member rejoins: the join response carries their NEW seat under the
    // SAME party id. The connection must re-open or the new seat never arms.
    act(() => {
      queryClient.setQueryData(partyKeys.detail("p-1"), partyDetail());
    });

    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(2));
    expect(FakeEventSource.instances[1].closed).toBe(false);
    expect(result.current.status).not.toBe("evicted");
  });

  it("flips to evicted the moment a live room event drops the caller's seat", async () => {
    setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    act(() => fireOpen());
    await waitFor(() => expect(result.current.status).toBe("connected"));

    // The sweep evicts this seat (revocation) — the room keeps going for the
    // others, and the broadcast no longer carries the caller. Eviction is
    // terminal even while the connection is open.
    act(() => {
      FakeEventSource.instances[0].emit("party.updated", {
        state: "live",
        seats: [seat("u-2", "Bob")],
        transport: null,
      });
    });

    await waitFor(() => expect(result.current.status).toBe("evicted"));
    expect(FakeEventSource.instances[0].closed).toBe(true);
  });

  it("does NOT evict when the reconnect refetch fails transiently (network blip)", async () => {
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    const detailGet = api("party.parties.getById.get");
    detailGet.mockClear();
    detailGet.mockRejectedValue(new TypeError("Failed to fetch"));

    act(() => fireError());

    // The transient failure must NOT self-evict: the browser keeps retrying
    // the SSE and the seat is presumably still there.
    await waitFor(() => expect(detailGet).toHaveBeenCalled());
    expect(result.current.status).not.toBe("evicted");
    expect(FakeEventSource.instances[0].closed).toBe(false);
  });

  it("reads a gone room as ENDED for a seated member (the room ended, not the seat)", async () => {
    // A 404 on the detail refetch means the ROOM is gone — and this handler
    // only runs while the caller holds a seat, while a seat eviction never
    // removes the room. So a gone verdict is the room ending (last-member
    // teardown; the terminal party.ended may have been lost in the SSE close
    // race). It must read as ENDED — the tail plays out — not as the blocking
    // eviction overlay (MAR-049).
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    const detailGet = api("party.parties.getById.get");
    detailGet.mockClear();
    detailGet.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "party not found" },
      response: new Response(),
    });

    act(() => fireError());

    await waitFor(() => expect(result.current.status).toBe("ended"));
    expect(result.current.endedReason).toBe("item_completed");
    expect(FakeEventSource.instances[0].closed).toBe(true);
  });

  it("marks the room ended on party.ended and stops the stream", async () => {
    setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    act(() => {
      FakeEventSource.instances[0].emit("party.ended", { reason: "item_completed" });
    });

    await waitFor(() => expect(result.current.status).toBe("ended"));
    expect(result.current.endedReason).toBe("item_completed");
    expect(FakeEventSource.instances[0].closed).toBe(true);
  });

  it("keeps an ended room ended when the stream errors right after party.ended (close race)", async () => {
    // The server removes the room at teardown right after delivering the
    // terminal party.ended; the browser's error/retry can fire before React
    // closes the EventSource, and its refetch 404s on the removed room. That
    // must not override the ended state with the blocking eviction UI
    // (MAR-049).
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

    const detailGet = api("party.parties.getById.get");
    detailGet.mockClear();
    detailGet.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "party not found" },
      response: new Response(),
    });

    // Deliver party.ended and fire the connection error in the same tick —
    // the error handler is still registered, but the ended state must win.
    act(() => {
      FakeEventSource.instances[0].emit("party.ended", { reason: "item_completed" });
      fireError();
    });

    await waitFor(() => expect(result.current.status).toBe("ended"));
    expect(result.current.endedReason).toBe("item_completed");
    expect(detailGet).not.toHaveBeenCalled();
  });
});
