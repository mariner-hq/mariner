import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { subscribeToEvents } from "@/hooks/use-event-source";

/**
 * Minimal EventSource stand-in: jsdom doesn't implement it, and the hook
 * under test only needs addEventListener/removeEventListener/close plus a way
 * to emit named messages.
 */
class FakeEventSource {
  static instances: FakeEventSource[] = [];
  listeners = new Map<string, Set<(event: MessageEvent<string>) => void>>();
  closed = false;

  constructor(public url: string) {
    FakeEventSource.instances.push(this);
  }

  addEventListener(name: string, fn: (event: MessageEvent<string>) => void): void {
    const set = this.listeners.get(name) ?? new Set();
    set.add(fn);
    this.listeners.set(name, set);
  }

  removeEventListener(name: string, fn: (event: MessageEvent<string>) => void): void {
    this.listeners.get(name)?.delete(fn);
  }

  close(): void {
    this.closed = true;
  }

  emit(name: string, data: string): void {
    this.listeners.get(name)?.forEach((fn) => fn(new MessageEvent(name, { data })));
  }
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("subscribeToEvents", () => {
  it("opens one EventSource and routes named messages to the handler", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToEvents("scan.started", handler);

    expect(FakeEventSource.instances).toHaveLength(1);
    expect(FakeEventSource.instances[0].url).toBe("/api/v1/events");

    FakeEventSource.instances[0].emit("scan.started", '{"event":"scan.started","library_id":"l1"}');
    expect(handler).toHaveBeenCalledWith({
      event: "scan.started",
      library_id: "l1",
    });
    unsubscribe();
  });

  it("ignores messages for other event names", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToEvents("scan.started", handler);

    FakeEventSource.instances[0].emit("scan.completed", '{"event":"scan.completed"}');
    expect(handler).not.toHaveBeenCalled();
    unsubscribe();
  });

  it("drops malformed payloads without throwing", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToEvents("scan.started", handler);

    FakeEventSource.instances[0].emit("scan.started", "not json{");
    expect(handler).not.toHaveBeenCalled();
    unsubscribe();
  });

  it("unsubscribes the handler and closes the connection with the last subscriber", () => {
    const handler = vi.fn();
    const unsubscribe = subscribeToEvents("scan.started", handler);

    unsubscribe();
    expect(FakeEventSource.instances[0].closed).toBe(true);

    // After close, emitting must not call the handler.
    FakeEventSource.instances[0].emit("scan.started", '{"event":"scan.started"}');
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

    FakeEventSource.instances[0].emit("scan.started", '{"event":"scan.started"}');
    expect(a).not.toHaveBeenCalled();
    expect(b).toHaveBeenCalledTimes(1);
    unsubscribeB();
  });
});
