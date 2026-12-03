/**
 * Minimal EventSource stand-in for jsdom, which doesn't implement it. Stub it as
 * the global, then drive `instances[0]` via `open`/`fail`/`retry`/`emit`.
 */

export class FakeEventSource {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSED = 2;
  static instances: FakeEventSource[] = [];
  listeners = new Map<string, Set<(event: MessageEvent<string>) => void>>();
  /** Mirrors the browser's readyState so the wrapper can tell a transient
   *  error (CONNECTING, browser retrying) from a fatal one (CLOSED). */
  readyState = FakeEventSource.CONNECTING;
  closed = false;
  /** Connection-level handlers the module under test assigns. */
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
    this.readyState = FakeEventSource.CLOSED;
  }

  /** Simulate a successful connection. */
  open(): void {
    this.readyState = FakeEventSource.OPEN;
    this.onopen?.(new Event("open"));
  }

  /** Simulate a reconnect. The wrapper suppresses the initial open's observer
   *  callbacks, so this fires the open event twice. */
  reconnect(): void {
    this.open();
    this.onopen?.(new Event("open"));
  }

  /** Fatal failure (the browser gives up). */
  fail(): void {
    this.readyState = FakeEventSource.CLOSED;
    this.onerror?.(new Event("error"));
  }

  /** Simulate a transient failure the browser will retry. */
  retry(): void {
    this.readyState = FakeEventSource.CONNECTING;
    this.onerror?.(new Event("error"));
  }

  emit(name: string, payload: Record<string, unknown>): void {
    const data = JSON.stringify({ event: name, ...payload });
    this.listeners
      .get(name)
      ?.forEach((fn) => fn(new MessageEvent(name, { data })));
  }
}
