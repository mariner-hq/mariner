/**
 * Minimal EventSource stand-in: jsdom doesn't implement it. Test files that
 * need an SSE feed can import this instead of copying the class inline.
 *
 * Usage:
 *   beforeEach(() => {
 *     FakeEventSource.instances = [];
 *     vi.stubGlobal("EventSource", FakeEventSource);
 *   });
 *   afterEach(() => vi.unstubAllGlobals());
 *
 *   // Emit a named event:
 *   FakeEventSource.instances[0].emit("scan.started", { library_id: "l1" });
 */

export class FakeEventSource {
  static instances: FakeEventSource[] = [];
  listeners = new Map<string, Set<(event: MessageEvent<string>) => void>>();
  closed = false;
  /** Connection-level handlers, mirroring EventSource's own — the module
   *  under test assigns these; tests fire them to simulate connect/error. */
  onopen: ((event: Event) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;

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

  /** Emit a named SSE message — builds the MessageEvent + JSON payload. */
  emit(name: string, payload: Record<string, unknown>): void {
    const data = JSON.stringify({ event: name, ...payload });
    this.listeners
      .get(name)
      ?.forEach((fn) => fn(new MessageEvent(name, { data })));
  }
}
