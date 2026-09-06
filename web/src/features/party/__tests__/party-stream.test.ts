import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FakeEventSource } from "@/test/mocks/event-source";
import {
  closePartyStream,
  subscribeToParty,
} from "@/features/party/lib/party-stream";

const PARTY_URL = "/api/v1/parties/p-1/events";

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("subscribeToParty", () => {
  it("opens one EventSource per party and routes named messages to the handler", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToParty("p-1", "party.updated", handler);

    expect(FakeEventSource.instances).toHaveLength(1);
    expect(FakeEventSource.instances[0].url).toBe(PARTY_URL);

    FakeEventSource.instances[0].emit("party.updated", {
      state: "live",
      seats: [{ user_id: "u-1", display_name: "Alice", ready: true, connected: true }],
      transport: null,
    });
    expect(handler).toHaveBeenCalledWith({
      event: "party.updated",
      state: "live",
      seats: [{ user_id: "u-1", display_name: "Alice", ready: true, connected: true }],
      transport: null,
    });
    unsubscribe();
  });

  it("shares one connection across subscribers to the same party", () => {
    const a = vi.fn();
    const b = vi.fn();
    const unsubscribeA = subscribeToParty("p-1", "party.updated", a);
    const unsubscribeB = subscribeToParty("p-1", "party.updated", b);
    expect(FakeEventSource.instances).toHaveLength(1);

    unsubscribeA();
    expect(FakeEventSource.instances[0].closed).toBe(false);
    FakeEventSource.instances[0].emit("party.updated", { state: "lobby", seats: [], transport: null });
    expect(b).toHaveBeenCalledTimes(1);

    unsubscribeB();
    expect(FakeEventSource.instances[0].closed).toBe(true);
  });

  it("uses separate connections for different parties", () => {
    const offA = subscribeToParty("p-1", "party.updated", vi.fn());
    const offB = subscribeToParty("p-2", "party.updated", vi.fn());
    expect(FakeEventSource.instances).toHaveLength(2);
    expect(FakeEventSource.instances[1].url).toBe("/api/v1/parties/p-2/events");
    offA();
    offB();
  });

  it("drops malformed payloads without throwing", () => {
    const handler = vi.fn();
    const off = subscribeToParty("p-1", "party.updated", handler);
    // Bypass emit() to simulate a raw malformed message.
    FakeEventSource.instances[0].listeners
      .get("party.updated")
      ?.forEach((fn) => fn(new MessageEvent("party.updated", { data: "not json{" })));
    expect(handler).not.toHaveBeenCalled();
    off();
  });

  it("ignores messages for other event names and unknown event fields", () => {
    const handler = vi.fn();
    const off = subscribeToParty("p-1", "party.transport", handler);
    FakeEventSource.instances[0].emit("party.updated", { state: "live", seats: [], transport: null });
    expect(handler).not.toHaveBeenCalled();
    off();
  });

  it("closePartyStream drops the connection and stale unsubscribes no-op", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToParty("p-1", "party.updated", handler);
    expect(FakeEventSource.instances[0].closed).toBe(false);

    closePartyStream("p-1");
    expect(FakeEventSource.instances[0].closed).toBe(true);

    // A new subscriber re-opens a fresh connection; the stale unsubscribe must
    // not decrement the new room's ref count (which would close it early).
    const later = vi.fn();
    const unsubscribeLater = subscribeToParty("p-1", "party.updated", later);
    expect(FakeEventSource.instances).toHaveLength(2);
    unsubscribe();
    unsubscribeLater();
    expect(FakeEventSource.instances[1].closed).toBe(true);
  });
});
