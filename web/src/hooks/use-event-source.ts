import { useEffect, useRef } from "react";

/**
 * Single SSE integration point: one ref-counted `EventSource` on `/api/v1/events`, routing on the
 * `event:` field. Events are invalidation hints, not a durable log; a fatal close (401/403) leaves the
 * browser CLOSED, so this wrapper recreates it with exponential backoff, and subscribers can refetch
 * after a gap via the open observer (or give up via the unavailable observer).
 */

export interface SsePayload {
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
    // A reconnect is a recovery point: every observer refetches, so events missed during the gap
    // cannot leave stale UI. The initial open is not a reconnect — the mount fetch already ran.
    if (reconnected) {
      for (const fn of openListeners) fn();
    }
  };
  es.onerror = () => {
    // Transient errors leave the browser retrying (CONNECTING); a fatal status (401/403) closes it permanently.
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
    // Retry budget spent (revoked/expired session, persistent 5xx): the subscribers' REST polls are the fallback.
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
  // Non-browser runtimes (SSR, jsdom without a polyfill) get no live updates; queries stay the source of truth.
  if (typeof EventSource === "undefined") {
    return () => {};
  }

  const listener: MessageListener = (event: MessageEvent<string>) => {
    let payload: SsePayload;
    try {
      // The `event:` field already filtered this message.
      payload = JSON.parse(event.data) as SsePayload;
    } catch {
      // Malformed payload — drop it; the stream is live-only and best-effort.
      return;
    }
    // Handler errors propagate to the console; only the JSON parse is guarded here.
    handler(payload);
  };

  const listeners = handlers.get(name) ?? new Set<MessageListener>();
  listeners.add(listener);
  handlers.set(name, listeners);
  subscribers += 1;

  // A fresh subscription after a give-up gets a new attempt budget (re-authenticated user, recovered server).
  if (!source && reconnectTimer === undefined) reconnectAttempt = 0;

  const existing = source;
  if (existing && !isClosed(existing)) {
    existing.addEventListener(name, listener);
  } else {
    ensureSource();
  }

  return () => {
    // Drop from the map too (so a reconnect does not reattach it), and from whichever source is live now.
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

export function subscribeToEventSourceUnavailable(fn: UnavailableListener): () => void {
  unavailableListeners.add(fn);
  return () => {
    unavailableListeners.delete(fn);
  };
}

/**
 * Subscribe a component to SSE events. `names` is usually an inline array, so the subscription is keyed
 * on the joined names rather than array identity. `onOpen` fires after a reconnect, not the initial open.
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
  // Latest-handler refs, written after commit (never during render) so renders stay pure; SSE callbacks
  // arrive asynchronously, so the effect has already run.
  useEffect(() => {
    handlerRef.current = handler;
  }, [handler]);
  useEffect(() => {
    onOpenRef.current = onOpen;
  }, [onOpen]);
  useEffect(() => {
    onUnavailableRef.current = onUnavailable;
  }, [onUnavailable]);
  // Stable key: the joined names — depending on the inline array would resubscribe on every render.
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
