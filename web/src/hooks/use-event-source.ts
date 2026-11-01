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
 * The connection is best-effort: the browser reconnects automatically, and a
 * malformed payload is dropped without throwing. When the last subscriber
 * leaves, the connection is closed; the next subscriber opens a fresh one.
 */

export interface SsePayload {
  /** The event name (mirrors the `event:` field). */
  event?: string;
  [key: string]: unknown;
}

type Handler = (payload: SsePayload) => void;
type MessageListener = (event: MessageEvent<string>) => void;

const handlers = new Map<string, Set<MessageListener>>();
let source: EventSource | null = null;
let subscribers = 0;

function ensureSource(): EventSource {
  if (source) return source;
  const es = new EventSource("/api/v1/events");
  es.onerror = () => {
    // The browser auto-reconnects; keep the single instance alive. Nothing
    // to do here beyond not throwing — a dead connection simply delivers
    // no events until it recovers.
  };
  source = es;
  return es;
}

/** Subscribe to one SSE event name. Returns an unsubscribe function. */
export function subscribeToEvents(name: string, handler: Handler): () => void {
  // Non-browser runtimes (SSR, jsdom without a polyfill) get no live updates;
  // queries remain the source of truth.
  if (typeof EventSource === "undefined") {
    return () => {};
  }
  const es = ensureSource();
  const listener = (event: MessageEvent<string>) => {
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
  es.addEventListener(name, listener);
  const set = handlers.get(name) ?? new Set();
  set.add(listener);
  handlers.set(name, set);
  subscribers += 1;

  return () => {
    es.removeEventListener(name, listener);
    set.delete(listener);
    if (set.size === 0) handlers.delete(name);
    subscribers -= 1;
    if (subscribers === 0) {
      es.close();
      source = null;
    }
  };
}

/**
 * Subscribe a React component to SSE events. `names` is an inline array from
 * the caller; the subscription is keyed on the joined names, not the array
 * identity, so the connection survives re-renders.
 */
export function useSseEvents(names: readonly string[], handler: Handler): void {
  const handlerRef = useRef(handler);
  // Latest-handler ref, written after commit (never during render) so renders
  // stay pure — the SSE callback always dispatches through the newest
  // handler (events arrive asynchronously, so the effect has run by then).
  useEffect(() => {
    handlerRef.current = handler;
  }, [handler]);
  // Stable key: the joined names. `names` itself is usually an inline array
  // literal — depending on it would resubscribe on every render.
  const key = names.join("\u0000");

  useEffect(() => {
    const unsubscribes = names.map((name) =>
      subscribeToEvents(name, (payload) => handlerRef.current(payload)),
    );
    return () => unsubscribes.forEach((unsubscribe) => unsubscribe());
    // eslint-disable-next-line react-hooks/exhaustive-deps -- names is stable for a given key
  }, [key]);
}
