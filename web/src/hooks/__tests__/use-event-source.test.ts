import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  MAX_SSE_RECONNECT_ATTEMPTS,
  subscribeToEventSourceOpen,
  subscribeToEventSourceUnavailable,
  subscribeToEvents,
} from "@/hooks/use-event-source";
import { FakeEventSource } from "@/test/mocks/event-source";

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("subscribeToEvents", () => {
  it("opens one EventSource and routes named messages to the handler", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToEvents("scan.started", handler);

    expect(FakeEventSource.instances).toHaveLength(1);
    expect(FakeEventSource.instances[0].url).toBe("/api/v1/events");

    FakeEventSource.instances[0].emit("scan.started", { library_id: "l1" });
    expect(handler).toHaveBeenCalledWith({
      event: "scan.started",
      library_id: "l1",
    });
    unsubscribe();
  });

  it("ignores messages for other event names", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToEvents("scan.started", handler);

    FakeEventSource.instances[0].emit("scan.completed", {});
    expect(handler).not.toHaveBeenCalled();
    unsubscribe();
  });

  it("drops malformed payloads without throwing", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToEvents("scan.started", handler);

    // Bypass emit() to simulate a raw malformed message
    FakeEventSource.instances[0].listeners
      .get("scan.started")
      ?.forEach((fn) => fn(new MessageEvent("scan.started", { data: "not json{" })));
    expect(handler).not.toHaveBeenCalled();
    unsubscribe();
  });

  it("unsubscribes the handler and closes the connection with the last subscriber", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToEvents("scan.started", handler);

    unsubscribe();
    expect(FakeEventSource.instances[0].closed).toBe(true);

    // After close, emitting must not call the handler.
    FakeEventSource.instances[0].emit("scan.started", {});
    expect(handler).not.toHaveBeenCalled();
  });

  it("shares one connection across subscribers until the last one leaves", () => {
    const a = vi.fn();
    const b = vi.fn();
    const unsubscribeA = subscribeToEvents("scan.started", a);
    const unsubscribeB = subscribeToEvents("scan.started", b);

    expect(FakeEventSource.instances).toHaveLength(1);

    unsubscribeA();
    expect(FakeEventSource.instances[0].closed).toBe(false);

    FakeEventSource.instances[0].emit("scan.started", {});
    expect(a).not.toHaveBeenCalled();
    expect(b).toHaveBeenCalledTimes(1);
    unsubscribeB();
  });

  it("recreates a fatally closed source and reattaches every handler", () => {
    vi.useFakeTimers();
    const handler = vi.fn();
    const unsubscribe = subscribeToEvents("scan.started", handler);

    FakeEventSource.instances[0].fail();
    expect(FakeEventSource.instances[0].readyState).toBe(FakeEventSource.CLOSED);

    vi.advanceTimersByTime(2_000);
    expect(FakeEventSource.instances).toHaveLength(2);

    FakeEventSource.instances[1].emit("scan.started", { library_id: "l1" });
    expect(handler).toHaveBeenCalledWith({ event: "scan.started", library_id: "l1" });
    unsubscribe();
  });

  it("notifies open observers only after a reconnect, not the initial connect", () => {
    vi.useFakeTimers();
    const open = vi.fn();
    const unsubscribeOpen = subscribeToEventSourceOpen(open);
    const unsubscribe = subscribeToEvents("scan.started", () => {});

    FakeEventSource.instances[0].open();
    expect(open).not.toHaveBeenCalled();

    FakeEventSource.instances[0].fail();
    vi.advanceTimersByTime(2_000);
    FakeEventSource.instances[1].open();
    expect(open).toHaveBeenCalledTimes(1);

    unsubscribe();
    unsubscribeOpen();
  });

  it("gives up after the fatal-close retry budget and notifies unavailable", () => {
    vi.useFakeTimers();
    const unavailable = vi.fn();
    const unsubscribeUnavailable = subscribeToEventSourceUnavailable(unavailable);
    const unsubscribe = subscribeToEvents("scan.started", () => {});

    for (let i = 0; i <= MAX_SSE_RECONNECT_ATTEMPTS; i += 1) {
      FakeEventSource.instances.at(-1)!.fail();
      vi.advanceTimersByTime(31_000);
    }

    expect(unavailable).toHaveBeenCalledTimes(1);
    const attempts = FakeEventSource.instances.length;
    vi.advanceTimersByTime(60_000);
    expect(FakeEventSource.instances).toHaveLength(attempts);

    unsubscribe();
    unsubscribeUnavailable();
  });
});
