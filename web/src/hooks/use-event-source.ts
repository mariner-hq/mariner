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
 * with exponential backoff. Subscribers can register a reconnect observer and
 * refetch their authoritative REST snapshot after a gap, or an unavailable
 * observer for the give-up path (the REST polls remain the fallback).
 */

export interface SsePayload {
  /** The event name (mirrors the `event:` field). */
  event?: string;
  [key: string]: unknown;
}

type Handler = (payload: SsePayload) => void;
type MessageListener = (event: MessageEvent<string>) => void;
type OpenListener = () => void;
type UnavailableListener = () => void;

/** Fatal-close retries before the wrapper gives up and tells subscribers. */
export const MAX_SSE_RECONNECT_ATTEMPTS = 6;

const handlers = new Map<string, Set<MessageListener>>();
const openListeners = new Set<OpenListener>();
const unavailableListeners = new Set<UnavailableListener>();
let source: EventSource | null = null;
let subscribers = 0;
let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
let reconnectAttempt = 0;
let openedOnce = false;

function isClosed(es: EventSource): boolean {
  return es.readyState === EventSource.CLOSED;
}

function attachLifecycle(es: EventSource): void {
  es.onopen = () => {
    const reconnected = openedOnce;
    openedOnce = true;
    reconnectAttempt = 0;
    // A reconnect is a recovery point: every observer refetches its snapshot,
    // so events missed during the gap cannot leave stale UI. The initial open
    // is not a reconnect — the mount fetch already ran, and notifying every
    // hook here would double every page-load query.
    if (reconnected) {
      for (const fn of openListeners) fn();
    }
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
  if (reconnectAttempt >= MAX_SSE_RECONNECT_ATTEMPTS) {
    // The browser gave up permanently (revoked/expired session, persistent
    // 5xx). Stop retrying; the subscribers' REST polls are the fallback.
    for (const fn of unavailableListeners) fn();
    return;
  }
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

  // A fresh subscription after the previous source gave up gets a new
  // attempt budget (the user may have re-authenticated or a server recovered).
  if (!source && reconnectTimer === undefined) reconnectAttempt = 0;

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
      openedOnce = false;
    }
  };
}

/** Register a reconnect observer (fires after a gap, not the initial open). */
export function subscribeToEventSourceOpen(fn: OpenListener): () => void {
  openListeners.add(fn);
  return () => {
    openListeners.delete(fn);
  };
}

/** Register a give-up observer (fires once the fatal-close retries exhaust). */
export function subscribeToEventSourceUnavailable(fn: UnavailableListener): () => void {
  unavailableListeners.add(fn);
  return () => {
    unavailableListeners.delete(fn);
  };
}

/**
 * Subscribe a React component to SSE events. `names` is an inline array from
 * the caller; the subscription is keyed on the joined names, not the array
 * identity, so the connection survives re-renders. `onOpen` fires after a
 * reconnect (not the initial open) — use it to refetch the authoritative
 * snapshot. `onUnavailable` fires once the fatal-close retry budget is spent.
 */
export function useSseEvents(
  names: readonly string[],
  handler: Handler,
  onOpen?: () => void,
  onUnavailable?: () => void,
): void {
  const handlerRef = useRef(handler);
  const onOpenRef = useRef(onOpen);
  const onUnavailableRef = useRef(onUnavailable);
  // Latest-handler ref, written after commit (never during render) so renders
  // stay pure — the SSE callback always dispatches through the newest
  // handler (events arrive asynchronously, so the effect has run by then).
  useEffect(() => {
    handlerRef.current = handler;
  }, [handler]);
  useEffect(() => {
    onOpenRef.current = onOpen;
  }, [onOpen]);
  useEffect(() => {
    onUnavailableRef.current = onUnavailable;
  }, [onUnavailable]);
  // Stable key: the joined names. `names` itself is usually an inline array
  // literal — depending on it would resubscribe on every render.
  const key = names.join("\u0000");

  useEffect(() => {
    const unsubscribes = names.map((name) =>
      subscribeToEvents(name, (payload) => handlerRef.current(payload)),
    );
    const unsubscribeOpen = subscribeToEventSourceOpen(() => onOpenRef.current?.());
    const unsubscribeUnavailable = subscribeToEventSourceUnavailable(() =>
      onUnavailableRef.current?.(),
    );
    return () => {
      unsubscribes.forEach((unsubscribe) => unsubscribe());
      unsubscribeOpen();
      unsubscribeUnavailable();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- names is stable for a given key
  }, [key]);
}
