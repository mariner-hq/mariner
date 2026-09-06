import { useEffect, useRef } from "react";

import { parsePartyRoomEvent, partyEventsUrl, PARTY_EVENT_NAMES } from "@/features/party/lib/party-types";
import type { PartyEventName, PartyRoomEvent } from "@/features/party/lib/party-types";

/**
 * The party room channel (MAR-049): ONE `EventSource` per party id on
 * `/api/v1/parties/{id}/events`, ref-counted across every subscriber in the
 * tab, with event-name routing on the `event:` field — the per-party sibling
 * of `use-event-source.ts` (ADR-046). The global domain-event source stays
 * untouched; this channel is separate because it is membership-scoped and
 * carries the room's control/sync events.
 *
 * The connection IS the seat's liveness signal server-side: the server
 * treats a new connection for an already-seated user as the reconnect
 * signal and clears the seat's grace clock (plan §7.6). So a reconnect needs
 * NO client action beyond the browser's own retry — never POST join on
 * reconnect (join only creates a NEW seat). Reconnect recovery = refetching
 * the party detail on open, which the room hook (`use-party-room`) owns.
 *
 * `onopen`/`onerror` listeners let the hook refetch on reconnect and detect
 * eviction (a browser EventSource retries a 404 forever without telling the
 * page). `closePartyStream` force-closes an evicted/ended room's connection.
 */

type Handler = (event: PartyRoomEvent) => void;
type MessageListener = (event: MessageEvent<string>) => void;

interface RoomConnection {
  source: EventSource;
  subscribers: number;
  listeners: Map<PartyEventName, Set<MessageListener>>;
  opens: Set<() => void>;
  errors: Set<() => void>;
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
  };
  source.onopen = () => {
    room.opens.forEach((fn) => fn());
  };
  source.onerror = () => {
    // The browser auto-reconnects; the room hook decides what a failed
    // connection means (refetch detail → eviction?) — keep the connection
    // alive here and just notify.
    room.errors.forEach((fn) => fn());
  };
  rooms.set(partyId, room);
  return room;
}

function teardownRoom(partyId: string): void {
  const room = rooms.get(partyId);
  if (!room) return;
  room.source.close();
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
    // A stale unsubscribe (the room was force-closed and re-opened) must not
    // touch the new connection's ref count.
    if (rooms.get(partyId) !== room) return;
    room.source.removeEventListener(name, listener);
    set.delete(listener);
    if (set.size === 0) room.listeners.delete(name);
    room.subscribers -= 1;
    if (room.subscribers === 0) teardownRoom(partyId);
  };
}

/** Register a connection-open observer (fires per reconnect). */
export function onPartyOpen(partyId: string, fn: () => void): () => void {
  const room = ensureRoom(partyId);
  room.opens.add(fn);
  return () => room.opens.delete(fn);
}

/** Register a connection-error observer (fires per failed reconnect). */
export function onPartyError(partyId: string, fn: () => void): () => void {
  const room = ensureRoom(partyId);
  room.errors.add(fn);
  return () => room.errors.delete(fn);
}

/** Force-close a room's connection and drop its state. Used when the caller
 *  decides the room is gone/evicted — the browser would otherwise retry the
 *  404 forever. */
export function closePartyStream(partyId: string): void {
  teardownRoom(partyId);
}

/**
 * Subscribe a component to all four room-channel event names. Handlers run
 * through a ref so the subscription survives re-renders; keyed on partyId
 * (stable), never on the inline handler/array.
 */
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
