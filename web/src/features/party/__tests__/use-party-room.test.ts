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
import { usePartyJoin, usePartyReady, usePartyStart } from "@/features/party/hooks/use-party-actions";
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
  vi.clearAllMocks();
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("replaces a closed handshake after membership refresh and restores event delivery", async () => {
  const api = setupApi();
  const { wrapper } = sharedClient();
  const onEvent = vi.fn();
  const { result, unmount } = renderHook(() => usePartyRoom("p-1", onEvent), { wrapper });
  await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
  vi.useFakeTimers();
  const first = FakeEventSource.instances[0];
  await act(async () => { first.fail(); });
  expect(api("party.parties.getById.get")).toHaveBeenCalledTimes(2);
  expect(result.current.status).toBe("connecting");
  await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
  expect(FakeEventSource.instances).toHaveLength(2);
  const second = FakeEventSource.instances[1];
  expect(second.url).toBe(first.url);
  await act(async () => { second.open(); });
  expect(result.current.status).toBe("connected");
  act(() => { second.emit("party.chat", { message: chatMessage(1) }); });
  expect(onEvent).toHaveBeenCalledOnce();
  await act(async () => { second.retry(); await vi.advanceTimersByTimeAsync(5000); });
  expect(FakeEventSource.instances).toHaveLength(2);
  await act(async () => { second.fail(); });
  unmount();
  await vi.advanceTimersByTimeAsync(5000);
  expect(FakeEventSource.instances).toHaveLength(2);
});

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
  it.each(["backfill", "event"])("deduplicates queued chat with %s first", async (first) => {
    const api = setupApi();
    const { wrapper, queryClient } = sharedClient();
    renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    api("party.parties.getById.get").mockResolvedValue(apiOk(partyDetail({
      recent_chat: [chatMessage(5), chatMessage(6)],
    })));
    const source = FakeEventSource.instances[0];
    const send = (id: number) => source.emit("party.chat", { message: chatMessage(id) });
    await act(async () => { source.open(); if (first === "event") send(6); });
    act(() => { if (first === "backfill") send(6); send(7); send(5); });
    expect(queryClient.getQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"))?.map((m) => m.id))
      .toEqual([5, 6, 7]);
  });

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
    // The detail row must not churn per message.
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

    act(() => {
      FakeEventSource.instances[0].emit("party.chat", { message: chatMessage(0, "before blip") });
    });
    await waitFor(() =>
      expect(queryClient.getQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"))).toHaveLength(1),
    );

    // The reconnect refetch returns the full ring, so the cache is REPLACED.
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
  it("recovers a missed pause after a transient reconnect failure without another event", async () => {
    const api = setupApi();
    const { queryClient, wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    vi.useFakeTimers();
    const source = FakeEventSource.instances[0];
    await act(async () => { source.open(); });
    await act(async () => { source.retry(); });
    const read = api("party.parties.getById.get");
    read.mockClear();
    const paused = { ...partyDetail().transport, playing: false, position_seconds: 91 };
    read.mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValue(apiOk(partyDetail({ transport: paused })));
    await act(async () => { source.open(); await vi.advanceTimersByTimeAsync(999); });
    expect(read).toHaveBeenCalledTimes(1);
    await act(async () => { await vi.advanceTimersByTimeAsync(1); });
    expect(queryClient.getQueryData<PartyDetail>(partyKeys.detail("p-1"))?.transport).toEqual(paused);
    expect(result.current.status).toBe("connected");
    await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("aborts an in-flight recovery retry when a replacement connection opens", async () => {
    const api = setupApi();
    const { queryClient, wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    vi.useFakeTimers();
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const read = api("party.parties.getById.get");
    const paused = { ...partyDetail().transport, playing: false, position_seconds: 31 };
    let previous: AbortSignal | undefined;
    read.mockClear().mockRejectedValueOnce(new TypeError("offline"))
      .mockImplementationOnce(async (_id: string, init: RequestInit) => {
        previous = init.signal ?? undefined;
        await held;
        return apiOk(partyDetail({ seats: [] }));
      })
      .mockResolvedValue(apiOk(partyDetail({ transport: paused })));
    await act(async () => { fireOpen(); await vi.advanceTimersByTimeAsync(1000); });
    expect(previous?.aborted).toBe(false);
    await act(async () => { fireOpen(); });
    expect(previous?.aborted).toBe(true);
    await act(async () => { release(); await vi.advanceTimersByTimeAsync(60_000); });
    expect(read).toHaveBeenCalledTimes(3);
    expect(result.current.status).toBe("connected");
    expect(queryClient.getQueryData<PartyDetail>(partyKeys.detail("p-1"))?.transport).toEqual(paused);
  });

  it("recovers when a failed query refetch supersedes the reconnect snapshot", async () => {
    const api = setupApi();
    const { queryClient, wrapper } = sharedClient();
    renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    vi.useFakeTimers();
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const paused = { ...partyDetail().transport, playing: false, position_seconds: 31 };
    const read = api("party.parties.getById.get");
    read.mockClear().mockImplementationOnce(async () => {
      await held;
      return apiOk(partyDetail());
    }).mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValue(apiOk(partyDetail({ transport: paused })));
    await act(async () => { fireOpen(); });
    const queryKey = partyKeys.detail("p-1");
    await act(async () => {
      await queryClient.refetchQueries({ queryKey, exact: true });
      release();
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(read).toHaveBeenCalledTimes(3);
    expect(queryClient.getQueryData<PartyDetail>(queryKey)?.transport).toEqual(paused);
  });

  it("bounds recovery after repeated failures without evicting the viewer", async () => {
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    vi.useFakeTimers();
    const read = api("party.parties.getById.get");
    read.mockClear().mockRejectedValue(new TypeError("offline"));
    await act(async () => { fireOpen(); });
    for (const [index, delay] of [1000, 2000, 4000, 8000].entries()) {
      await act(async () => { await vi.advanceTimersByTimeAsync(delay - 1); });
      expect(read).toHaveBeenCalledTimes(index + 1);
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
    }
    await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
    expect(read).toHaveBeenCalledTimes(5);
    expect(result.current.status).toBe("connected");
    const retry = result.current.retrySync;
    expect(retry).toBeTypeOf("function");
    read.mockResolvedValue(apiOk(partyDetail()));
    await act(async () => { retry?.(); });
    expect(read).toHaveBeenCalledTimes(6);
    expect(result.current.retrySync).toBeNull();
    await act(async () => { retry?.(); await vi.advanceTimersByTimeAsync(60_000); });
    expect(read).toHaveBeenCalledTimes(6);
  });

  it.each(["unmount", "ended", "evicted", "reopened"])("cancels a pending retry when %s", async (reason) => {
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { unmount } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    vi.useFakeTimers();
    const read = api("party.parties.getById.get");
    read.mockClear().mockRejectedValueOnce(new TypeError("offline"));
    await act(async () => { fireOpen(); });
    const source = FakeEventSource.instances[0];
    await act(async () => {
      if (reason === "unmount") unmount();
      if (reason === "reopened") source.open();
      if (reason === "ended") source.emit("party.ended", { reason: "stream_failed" });
      if (reason === "evicted") source.emit("party.updated", {
        state: "live", seats: [seat("u-2", "Bob")], transport: null,
      });
    });
    await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
    expect(read).toHaveBeenCalledTimes(reason === "reopened" ? 2 : 1);
  });

  for (const action of ["ready", "start"] as const) {
    it.each(["GET", "POST"])("rechecks an ambiguous " + action + " against earlier discovery once, %s first", async (first) => {
      const api = setupApi();
      const { wrapper, queryClient } = sharedClient();
      const key = partyKeys.detail("p-1");
      const lobby = partyDetail({ state: "lobby", transport: null });
      queryClient.setQueryData(key, lobby);
      let releaseGet = () => {};
      let releasePost = () => {};
      const heldGet = new Promise<void>((resolve) => { releaseGet = resolve; });
      const heldPost = new Promise<void>((resolve) => { releasePost = resolve; });
      const current = partyDetail({
        transport: { ...partyDetail().transport, playing: false, position_seconds: 321 },
        recent_chat: [chatMessage(5)],
      });
      const get = api("party.parties.getById.get");
      get.mockImplementationOnce(async () => { await heldGet; return apiOk(lobby); })
        .mockResolvedValue(apiOk(current));
      const { result } = renderHook(() => ({ ready: usePartyReady(), start: usePartyStart(), room: usePartyRoom("p-1") }), { wrapper });
      await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
      const post = api(`party.parties.${action}.post`);
      post.mockImplementationOnce(async () => {
        await heldPost;
        return apiOk(action === "ready" ? lobby : partyDetail());
      });
      const request = action === "ready" ? result.current.ready.mutateAsync({ partyId: "p-1", ready: true })
        : result.current.start.mutateAsync("p-1");
      await waitFor(() => expect(post).toHaveBeenCalledOnce());
      for (const step of first === "GET" ? ["GET", "POST"] : ["POST", "GET"]) {
        await act(async () => {
          if (step === "POST") { releasePost(); await request; }
          else releaseGet();
        });
      }
      expect(queryClient.getQueryData(key)).toEqual(current);
      expect(queryClient.getQueryData(partyKeys.chat("p-1"))).toEqual(current.recent_chat);
      expect(get).toHaveBeenCalledTimes(2);
    });

    it.each(["GET", "POST"])("preserves replacement recovery after the " + action + " echo, %s first", async (first) => {
      const api = setupApi();
      const { wrapper, queryClient } = sharedClient();
      const get = api("party.parties.getById.get");
      const lobby = partyDetail({ state: "lobby", transport: null });
      get.mockResolvedValue(apiOk(lobby));
      const { result } = renderHook(() => ({ ready: usePartyReady(), start: usePartyStart(), room: usePartyRoom("p-1") }), { wrapper });
      await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
      const post = api(`party.parties.${action}.post`);
      let releasePost = () => {};
      let releaseGet = () => {};
      const heldPost = new Promise<void>((resolve) => { releasePost = resolve; });
      const heldGet = new Promise<void>((resolve) => { releaseGet = resolve; });
      const echo = action === "ready" ? lobby : partyDetail();
      post.mockImplementationOnce(async () => { await heldPost; return apiOk(echo); });
      const request = action === "ready" ? result.current.ready.mutateAsync({ partyId: "p-1", ready: true })
        : result.current.start.mutateAsync("p-1");
      await waitFor(() => expect(post).toHaveBeenCalledOnce());
      vi.useFakeTimers();
      get.mockResolvedValue(apiOk(echo));
      const source = FakeEventSource.instances[0];
      await act(async () => {
        source.emit(action === "ready" ? "party.updated" : "party.live", echo);
        source.fail();
        await vi.advanceTimersByTimeAsync(1000);
      });
      const recovered = partyDetail({
        transport: { ...partyDetail().transport, playing: false, position_seconds: 321 },
        seats: [seat("u-1", "Alice"), seat("u-3", "Carol")],
        recent_chat: [chatMessage(5)],
      });
      get.mockImplementationOnce(async () => { await heldGet; return apiOk(recovered); });
      act(() => { FakeEventSource.instances[1].open(); });
      for (const step of first === "GET" ? ["GET", "POST"] : ["POST", "GET"]) {
        await act(async () => {
          if (step === "POST") { releasePost(); await request; }
          else releaseGet();
        });
      }
      expect(queryClient.getQueryData(partyKeys.detail("p-1"))).toEqual(recovered);
      expect(queryClient.getQueryData(partyKeys.chat("p-1"))).toEqual(recovered.recent_chat);
      expect(result.current.room.status).toBe("connected");
      expect(get).toHaveBeenCalledTimes(3);
    });

    it.each(["evicted", "ended"])("retires held " + action + " on %s", async (terminal) => {
      const api = setupApi();
      const { wrapper, queryClient } = sharedClient();
      const { result } = renderHook(() => ({
        room: usePartyRoom("p-1"), ready: usePartyReady(), start: usePartyStart(),
      }), { wrapper });
      await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
      const post = api(`party.parties.${action}.post`);
      let release = () => {};
      const held = new Promise<void>((resolve) => { release = resolve; });
      post.mockImplementationOnce(async () => {
        await held;
        return apiOk(partyDetail({ state: "lobby", transport: null }));
      });
      const request = action === "ready" ? result.current.ready.mutateAsync({ partyId: "p-1", ready: true })
        : result.current.start.mutateAsync("p-1");
      await waitFor(() => expect(post).toHaveBeenCalledOnce());
      const source = FakeEventSource.instances[0];
      await act(async () => {
        source.open();
        if (terminal === "evicted") source.emit("party.updated", { state: "live", seats: [], transport: null });
        else source.emit("party.ended", { reason: "stream_failed" });
        release();
        await request;
      });
      expect(result.current.room.status).toBe(terminal);
      expect(queryClient.getQueryData(partyKeys.detail("p-1"))).toMatchObject({
        state: "live", ...(terminal === "evicted" ? { seats: [] } : {}),
      });
      expect(api("party.parties.getById.get")).toHaveBeenCalledTimes(2);
    });
  }

  it("does not undo a successful join when earlier mount discovery finishes", async () => {
    const api = setupApi();
    const { wrapper, queryClient } = sharedClient();
    const key = partyKeys.detail("p-1");
    const lobby = partyDetail({ state: "lobby", seats: [], transport: null });
    queryClient.setQueryData(key, lobby);
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    api("party.parties.getById.get").mockImplementationOnce(async () => { await held; return apiOk(lobby); });
    const joined = { ...lobby, seats: [seat("u-1", "Alice")] };
    api("party.parties.join.post").mockResolvedValue(apiOk(joined));
    const { result } = renderHook(() => ({ room: usePartyRoom("p-1"), join: usePartyJoin() }), { wrapper });
    await act(async () => { await result.current.join.mutateAsync("p-1"); });
    expect(queryClient.getQueryData(key)).toEqual(joined);
    await act(async () => { release(); });
    expect(queryClient.getQueryData(key)).toEqual(joined);
  });

  it("keeps live and paused transport over an older ready response while accepting the ready seats", async () => {
    const api = setupApi();
    const { wrapper, queryClient } = sharedClient();
    const lobby = partyDetail({ state: "lobby", transport: null });
    api("party.parties.getById.get").mockResolvedValue(apiOk(lobby));
    const { result } = renderHook(() => ({ room: usePartyRoom("p-1"), ready: usePartyReady() }), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const seats = [seat("u-1", "Alice")];
    api("party.parties.ready.post").mockImplementationOnce(async () => {
      await held;
      return apiOk({ ...lobby, seats });
    });
    const request = result.current.ready.mutateAsync({ partyId: "p-1", ready: true });
    await waitFor(() => expect(api("party.parties.ready.post")).toHaveBeenCalledOnce());
    const source = FakeEventSource.instances[0];
    const paused = { ...partyDetail().transport, playing: false, position_seconds: 321 };
    await act(async () => {
      source.emit("party.live", { transport: partyDetail().transport });
      source.emit("party.transport", { transport: paused });
      release();
      await request;
    });
    expect(queryClient.getQueryData(partyKeys.detail("p-1"))).toMatchObject({ state: "live", transport: paused, seats });
  });

  it.each(["initial", "open", "reconnect", "replacement"])(
    "keeps a paused seek over a held %s GET while backfilling seats and chat",
    async (path) => {
      const api = setupApi();
      const { wrapper, queryClient } = sharedClient();
      const key = partyKeys.detail("p-1");
      const get = api("party.parties.getById.get");
      let release = () => {};
      const held = new Promise<void>((resolve) => { release = resolve; });
      const snapshot = partyDetail({
        seats: [{ ...seat("u-1", "Alice"), connected: true }, seat("u-3", "Carol")],
        recent_chat: [chatMessage(5, "backfill")],
      });
      const hold = () => get.mockImplementationOnce(async () => { await held; return apiOk(snapshot); });
      if (path === "initial") {
        // A warm cache arms the stream while mount discovery is in flight.
        queryClient.setQueryData(key, partyDetail());
        hold();
      }
      const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
      await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
      vi.useFakeTimers();
      const first = FakeEventSource.instances[0];
      if (path === "reconnect") {
        await act(async () => { first.open(); });
        await act(async () => { first.retry(); });
      } else if (path === "replacement") {
        await act(async () => { first.fail(); await vi.advanceTimersByTimeAsync(1000); });
        expect(FakeEventSource.instances).toHaveLength(2);
      }
      const source = FakeEventSource.instances[path === "replacement" ? 1 : 0];
      if (path !== "initial") {
        hold();
        const reads = get.mock.calls.length;
        act(() => { source.open(); });
        expect(get).toHaveBeenCalledTimes(reads + 1);
      }
      const paused = {
        ...snapshot.transport, playing: false, position_seconds: 321,
        paused_by: { user_id: "u-2", display_name: "Bob" },
      };
      act(() => {
        for (const position_seconds of [10, 11, 12]) {
          source.emit("party.transport", { transport: { ...snapshot.transport, position_seconds } });
        }
        source.emit("party.transport", { transport: { ...paused, position_seconds: 12 } });
        source.emit("party.transport", { transport: paused });
        source.emit("party.chat", { message: chatMessage(6, "live") });
      });
      expect(queryClient.getQueryData<PartyDetail>(key)?.transport).toEqual(paused);
      await act(async () => { release(); await vi.advanceTimersByTimeAsync(0); });
      const detail = queryClient.getQueryData<PartyDetail>(key);
      expect(detail?.transport).toEqual(paused);
      expect(detail?.seats).toEqual(snapshot.seats);
      expect(queryClient.getQueryData(partyKeys.chat("p-1"))).toEqual([
        chatMessage(5, "backfill"), { ...chatMessage(6, "live"), avatar_key: null },
      ]);
      expect(result.current.status).not.toBe("evicted");
    },
  );

  it("retires an earlier mount GET when the stream opens, including its chat backfill", async () => {
    const api = setupApi();
    const { wrapper, queryClient } = sharedClient();
    const key = partyKeys.detail("p-1");
    queryClient.setQueryData(key, partyDetail());
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    const current = partyDetail({
      transport: { ...partyDetail().transport, playing: false, position_seconds: 321 },
      recent_chat: [chatMessage(5)],
    });
    api("party.parties.getById.get").mockImplementationOnce(async () => {
      await held;
      return apiOk(partyDetail({ seats: [], recent_chat: [chatMessage(5, "obsolete")] }));
    }).mockResolvedValue(apiOk(current));
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    await act(async () => { FakeEventSource.instances[0].open(); });
    expect(queryClient.getQueryData(key)).toEqual(current);
    await act(async () => { release(); });
    expect(queryClient.getQueryData(key)).toEqual(current);
    expect(queryClient.getQueryData(partyKeys.chat("p-1"))).toEqual(current.recent_chat);
    expect(result.current.status).toBe("connected");
  });

  it.each(["live", "updated", "evicted", "ended"])("orders a held refresh before party.%s", async (kind) => {
    const api = setupApi();
    const { wrapper, queryClient } = sharedClient();
    const key = partyKeys.detail("p-1");
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    api("party.parties.getById.get").mockImplementationOnce(async () => {
      await held;
      return apiOk(partyDetail({
        state: "lobby", transport: null, recent_chat: [chatMessage(1)],
        ...(kind === "updated" ? { seats: [] } : {}),
      }));
    });
    const source = FakeEventSource.instances[0];
    const seats = kind === "evicted" ? [seat("u-2", "Bob")] : [seat("u-1", "Alice")];
    const transport = { ...partyDetail().transport, playing: false, position_seconds: 73 };
    act(() => {
      source.open();
      if (kind === "ended") source.emit("party.ended", { reason: "stream_failed" });
      else if (kind === "live") source.emit("party.live", { transport });
      else source.emit("party.updated", { state: "live", seats, transport });
    });
    await act(async () => { release(); });
    const detail = queryClient.getQueryData<PartyDetail>(key);
    expect(detail?.state).toBe("live");
    if (kind !== "ended") expect(detail?.transport).toEqual(transport);
    if (kind === "updated" || kind === "evicted") expect(detail?.seats).toEqual(seats);
    if (kind === "evicted" || kind === "ended") {
      expect(result.current.status).toBe(kind);
      expect(queryClient.getQueryData(partyKeys.chat("p-1"))).toBeUndefined();
    } else {
      expect(result.current.status).toBe("connected");
      expect(source.closed).toBe(false);
      expect(queryClient.getQueryData(partyKeys.chat("p-1"))).toEqual([chatMessage(1)]);
    }
  });

  it("still evicts on a missing seat when a heartbeat supersedes only transport", async () => {
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    api("party.parties.getById.get").mockResolvedValue(apiOk(partyDetail({ seats: [] })));
    const source = FakeEventSource.instances[0];
    await act(async () => {
      source.open();
      source.emit("party.transport", { transport: partyDetail().transport });
    });
    await waitFor(() => expect(result.current.status).toBe("evicted"));
    expect(source.closed).toBe(true);
  });

  it("does not let a delayed failed-handshake refresh evict a recovered stream", async () => {
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    vi.useFakeTimers();
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    api("party.parties.getById.get").mockImplementationOnce(async () => {
      await held;
      return apiOk(partyDetail({ seats: [] }));
    });
    await act(async () => {
      FakeEventSource.instances[0].fail();
      await vi.advanceTimersByTimeAsync(1000);
      FakeEventSource.instances[1].open();
    });
    await act(async () => { release(); });
    expect(FakeEventSource.instances[1].closed).toBe(false);
    expect(result.current.status).toBe("connected");
  });

  it.each(["not_found", "forbidden"])("cancels closed-handshake retries on definitive %s", async (code) => {
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    vi.useFakeTimers();
    api("party.parties.getById.get").mockRejectedValue({ code, message: "gone" });
    await act(async () => { FakeEventSource.instances[0].fail(); });
    await vi.advanceTimersByTimeAsync(5000);
    expect(result.current.status).toBe("ended");
    expect(FakeEventSource.instances).toHaveLength(1);
  });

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
    // Pre-connect: the caller's seat is not connected yet, and Bob's ready
    // landed while the caller was away.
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

    // The detail is refetched, the seat is still there, and no join POST fires.
    await waitFor(() => expect(detailGet).toHaveBeenCalled());
    expect(joinPost).not.toHaveBeenCalled();
    expect(FakeEventSource.instances[0].closed).toBe(false);
  });

  it("surfaces eviction when a reconnect finds the caller's seat gone, and stops the stream", async () => {
    const api = setupApi();
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => usePartyRoom("p-1"), { wrapper });
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));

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

    api("party.parties.getById.get").mockResolvedValue(
      apiOk(partyDetail({ seats: [seat("u-2", "Bob")] })),
    );
    act(() => fireError());
    await waitFor(() => expect(result.current.status).toBe("evicted"));

    // Rejoining mints a NEW seat under the same party id, so the connection
    // must re-open or the seat never arms.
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

    // The sweep evicts this seat, and the broadcast no longer carries the caller.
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

    // A transient failure must not self-evict; the browser keeps retrying.
    await waitFor(() => expect(detailGet).toHaveBeenCalled());
    expect(result.current.status).not.toBe("evicted");
    expect(FakeEventSource.instances[0].closed).toBe(false);
  });

  it("reads a gone room as ENDED for a seated member (the room ended, not the seat)", async () => {
    // A 404 here means the ROOM is gone, not the seat: read it as ended so the
    // tail plays out instead of the blocking eviction overlay.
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
    // The server removes the room right after party.ended, so the close-race
    // error must not override the ended state.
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

    // Deliver party.ended and the error in the same tick; ended must win.
    act(() => {
      FakeEventSource.instances[0].emit("party.ended", { reason: "item_completed" });
      fireError();
    });

    await waitFor(() => expect(result.current.status).toBe("ended"));
    expect(result.current.endedReason).toBe("item_completed");
    expect(detailGet).not.toHaveBeenCalled();
  });
});
