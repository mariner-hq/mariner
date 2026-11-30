import { useEffect, useRef } from "react";

/**
 * Single SSE integration point: one `EventSource` on
 * `/api/v1/events`, ref-counted across every subscriber, with event-name
 * routing on the `event:` field the server sends.
 *
 * The server frames each message as `event: <name>` + `data: <json>` where
 * the JSON also embeds `"event": "<name>"`, so the browser fires a named
 * event and `MessageEvent.data` is the serialized payload.
 *
 * Events are invalidation HINTS, not a durable log. The browser reconnects
 * transient failures automatically; a fatal HTTP status (401/403) leaves
 * `EventSource` permanently CLOSED, so this wrapper recreates the connection
 * with exponential backoff. Subscribers can register an open observer and
 * refetch their authoritative REST snapshot on every (re)connect.
 */

export interface SsePayload {
  /** The event name (mirrors the `event:` field). */
  event?: string;
  [key: string]: unknown;
}

type Handler = (payload: SsePayload) => void;
type MessageListener = (event: MessageEvent<string>) => void;
type OpenListener = () => void;

const handlers = new Map<string, Set<MessageListener>>();
const openListeners = new Set<OpenListener>();
let source: EventSource | null = null;
let subscribers = 0;
let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
let reconnectAttempt = 0;

function isClosed(es: EventSource): boolean {
  return es.readyState === EventSource.CLOSED;
}

function attachLifecycle(es: EventSource): void {
  es.onopen = () => {
    reconnectAttempt = 0;
    // A new connection is a recovery point: every observer refetches its
    // snapshot, so events missed during the gap cannot leave stale UI.
    for (const fn of openListeners) fn();
  };
  es.onerror = () => {
    // Transient errors leave the browser retrying (CONNECTING). A fatal
    // status (401/403) closes it permanently; recreate it ourselves.
    if (!isClosed(es) || source !== es) return;
    source = null;
    scheduleReconnect();
  };
}

function attachHandlers(es: EventSource): void {
  for (const [name, listeners] of handlers) {
    for (const listener of listeners) {
      es.addEventListener(name, listener);
    }
  }
}

function ensureSource(): EventSource {
  if (source && !isClosed(source)) return source;
  if (source) source.close();
  if (reconnectTimer !== undefined) {
    clearTimeout(reconnectTimer);
    reconnectTimer = undefined;
  }
  const es = new EventSource("/api/v1/events");
  attachLifecycle(es);
  attachHandlers(es);
  source = es;
  return es;
}

function scheduleReconnect(): void {
  if (reconnectTimer !== undefined || subscribers === 0) return;
  const base = Math.min(30_000, 1_000 * 2 ** reconnectAttempt);
  reconnectAttempt += 1;
  const jitter = Math.floor(Math.random() * 250);
  reconnectTimer = setTimeout(() => {
    reconnectTimer = undefined;
    if (subscribers === 0 || source !== null) return;
    ensureSource();
  }, base + jitter);
}

/** Subscribe to one SSE event name. Returns an unsubscribe function. */
export function subscribeToEvents(name: string, handler: Handler): () => void {
  // Non-browser runtimes (SSR, jsdom without a polyfill) get no live updates;
  // queries remain the source of truth.
  if (typeof EventSource === "undefined") {
    return () => {};
  }

  const listener: MessageListener = (event: MessageEvent<string>) => {
    let payload: SsePayload;
    try {
      // The `event:` field already filtered this message — no re-check needed.
      payload = JSON.parse(event.data) as SsePayload;
    } catch {
      // Malformed payload — drop it. The stream is live-only and best-effort.
      return;
    }
    // Handler errors propagate to the browser console — don't silently swallow
    // them (the try/catch above only guards the JSON parse).
    handler(payload);
  };

  const listeners = handlers.get(name) ?? new Set<MessageListener>();
  listeners.add(listener);
  handlers.set(name, listeners);
  subscribers += 1;

  const existing = source;
  if (existing && !isClosed(existing)) {
    existing.addEventListener(name, listener);
  } else {
    ensureSource();
  }

  return () => {
    // The current source may be a replacement created after a fatal close;
    // remove from the map (so a later reconnect does not reattach it) and
    // from whichever source is live now.
    source?.removeEventListener(name, listener);
    const current = handlers.get(name);
    current?.delete(listener);
    if (current?.size === 0) handlers.delete(name);

    subscribers = Math.max(0, subscribers - 1);
    if (subscribers === 0) {
      source?.close();
      source = null;
      if (reconnectTimer !== undefined) {
        clearTimeout(reconnectTimer);
        reconnectTimer = undefined;
      }
      reconnectAttempt = 0;
    }
  };
}

/** Register a connection-open observer (fires on every connect/reconnect). */
export function subscribeToEventSourceOpen(fn: OpenListener): () => void {
  openListeners.add(fn);
  return () => {
    openListeners.delete(fn);
  };
}

/**
 * Subscribe a React component to SSE events. `names` is an inline array from
 * the caller; the subscription is keyed on the joined names, not the array
 * identity, so the connection survives re-renders. The optional `onOpen`
 * callback fires after every successful (re)connect — use it to refetch the
 * authoritative snapshot for the data this subscription invalidates.
 */
export function useSseEvents(
  names: readonly string[],
  handler: Handler,
  onOpen?: () => void,
): void {
  const handlerRef = useRef(handler);
  const onOpenRef = useRef(onOpen);
  // Latest-handler ref, written after commit (never during render) so renders
  // stay pure — the SSE callback always dispatches through the newest
  // handler (events arrive asynchronously, so the effect has run by then).
  useEffect(() => {
    handlerRef.current = handler;
  }, [handler]);
  useEffect(() => {
    onOpenRef.current = onOpen;
  }, [onOpen]);
  // Stable key: the joined names. `names` itself is usually an inline array
  // literal — depending on it would resubscribe on every render.
  const key = names.join("\u0000");

  useEffect(() => {
    const unsubscribes = names.map((name) =>
      subscribeToEvents(name, (payload) => handlerRef.current(payload)),
    );
    const unsubscribeOpen = subscribeToEventSourceOpen(() => onOpenRef.current?.());
    return () => {
      unsubscribes.forEach((unsubscribe) => unsubscribe());
      unsubscribeOpen();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- names is stable for a given key
  }, [key]);
}
