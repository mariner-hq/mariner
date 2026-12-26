import { useEffect, useRef } from "react";

import { parsePartyRoomEvent, partyEventsUrl, PARTY_EVENT_NAMES } from "@/features/party/lib/party-types";
import type { PartyEventName, PartyRoomEvent } from "@/features/party/lib/party-types";

/**
 * The party room channel: one ref-counted `EventSource` per party id, with
 * event-name routing on the `event:` field. The connection is the seat's
 * liveness signal server-side. The browser retries transient drops; we
 * replace terminally closed handshakes. `use-party-room` owns eviction.
 */

type Handler = (event: PartyRoomEvent) => void;
type MessageListener = (event: MessageEvent<string>) => void;

interface RoomConnection {
  source: EventSource;
  subscribers: number;
  listeners: Map<PartyEventName, Set<MessageListener>>;
  opens: Set<() => void>;
  errors: Set<() => void>;
  retryTimer?: ReturnType<typeof setTimeout>;
  retryDelay: number;
}

const rooms = new Map<string, RoomConnection>();

function ensureRoom(partyId: string): RoomConnection {
  const existing = rooms.get(partyId);
  if (existing) return existing;
  const source = new EventSource(partyEventsUrl(partyId));
  const room: RoomConnection = {
    source,
    subscribers: 0,
    listeners: new Map(),
    opens: new Set(),
    errors: new Set(),
    retryDelay: 1000,
  };
  rooms.set(partyId, room);
  attachRoom(partyId, room);
  return room;
}

function attachRoom(partyId: string, room: RoomConnection) {
  const { source } = room;
  room.listeners.forEach((listeners, name) => {
    listeners.forEach((listener) => source.addEventListener(name, listener));
  });
  source.onopen = () => {
    room.retryDelay = 1000;
    room.opens.forEach((fn) => fn());
  };
  source.onerror = () => {
    room.errors.forEach((fn) => fn());
    // CONNECTING means the browser already owns the retry. A non-200
    // handshake can instead leave a permanently CLOSED EventSource.
    if (source.readyState !== EventSource.CLOSED || room.retryTimer !== undefined || !room.subscribers) return;
    room.retryTimer = setTimeout(() => {
      room.retryTimer = undefined;
      if (rooms.get(partyId) !== room || source.readyState !== EventSource.CLOSED) return;
      detachRoom(room);
      room.source = new EventSource(partyEventsUrl(partyId));
      attachRoom(partyId, room);
    }, room.retryDelay);
    room.retryDelay = Math.min(15_000, room.retryDelay * 2);
  };
}

function detachRoom(room: RoomConnection) {
  room.source.onopen = null;
  room.source.onerror = null;
  room.listeners.forEach((listeners, name) => {
    listeners.forEach((listener) => room.source.removeEventListener(name, listener));
  });
  room.source.close();
}

function teardownRoom(partyId: string): void {
  const room = rooms.get(partyId);
  if (!room) return;
  clearTimeout(room.retryTimer);
  detachRoom(room);
  rooms.delete(partyId);
}

/** Subscribe to one room-channel event name. Returns an unsubscribe fn. */
export function subscribeToParty(partyId: string, name: PartyEventName, handler: Handler): () => void {
  const room = ensureRoom(partyId);
  const listener: MessageListener = (event) => {
    let payload: unknown;
    try {
      payload = JSON.parse(event.data);
    } catch {
      // Malformed payload — drop it. The stream is live-only and best-effort.
      return;
    }
    const parsed = parsePartyRoomEvent(payload);
    if (!parsed) return;
    handler(parsed);
  };
  room.source.addEventListener(name, listener);
  const set = room.listeners.get(name) ?? new Set();
  set.add(listener);
  room.listeners.set(name, set);
  room.subscribers += 1;

  return () => {
    // A stale unsubscribe must not touch a re-opened connection's ref count.
    if (rooms.get(partyId) !== room) return;
    room.source.removeEventListener(name, listener);
    set.delete(listener);
    if (set.size === 0) room.listeners.delete(name);
    room.subscribers -= 1;
    if (room.subscribers === 0) teardownRoom(partyId);
  };
}

export function onPartyOpen(partyId: string, fn: () => void): () => void {
  const room = ensureRoom(partyId);
  room.opens.add(fn);
  return () => room.opens.delete(fn);
}

export function onPartyError(partyId: string, fn: () => void): () => void {
  const room = ensureRoom(partyId);
  room.errors.add(fn);
  return () => room.errors.delete(fn);
}

/** Force-close a room's connection so the browser stops retrying a 404. */
export function closePartyStream(partyId: string): void {
  teardownRoom(partyId);
}

/** Subscribe a component to all four room event names, keyed on partyId. */
export function usePartyStream(partyId: string, handler: Handler): void {
  const handlerRef = useRef(handler);
  useEffect(() => {
    handlerRef.current = handler;
  }, [handler]);

  const key = partyId || "\u0000"; // empty party id = no room
  useEffect(() => {
    if (!partyId) return;
    const unsubscribes = PARTY_EVENT_NAMES.map((name) =>
      subscribeToParty(partyId, name, (event) => handlerRef.current(event)),
    );
    return () => unsubscribes.forEach((unsubscribe) => unsubscribe());
    // eslint-disable-next-line react-hooks/exhaustive-deps -- keyed on partyId
  }, [key]);
}
