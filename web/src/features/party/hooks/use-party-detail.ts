import { useQuery } from "@tanstack/react-query";
import type { Query, QueryClient } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { partyKeys } from "@/lib/query-keys";
import { PARTY_CHAT_CACHE_MAX } from "@/features/party/lib/party-constants";
import type { PartyChatMessage, PartyDetail, PartyRoomEvent } from "@/features/party/lib/party-types";

/**
 * Party detail fetch + cache helper: the initial snapshot and reconnect
 * refresh; live updates merge into the same key, except a live-room lobby
 * that passes `refetchInterval` because it does not open the SSE.
 */

type RoomFields = Partial<Pick<PartyDetail, "state" | "seats" | "transport">>;
type DetailEvent = Extract<PartyRoomEvent, { event: "party.updated" | "party.live" | "party.transport" }>;

type Intent = "join" | "start" | { ready: boolean };
interface PendingAction {
  intent: Intent;
  fields: RoomFields;
  observed: boolean;
  recovery: "none" | "ambiguous" | "after-echo";
}

// One timeline per cache entry across lobby/player navigation. SSE overlays
// only delivered fields. Join supersedes pre-join discovery. A GET started
// after the action's echo takes precedence over its POST. Other overlaps
// have no server ordering: settle the POST, then reconcile once.
interface Timeline {
  read?: RoomFields;
  action?: PendingAction;
  reconcile?: () => void;
}
const timelines = new WeakMap<Query, Timeline>();

function timeline(query: Query): Timeline {
  const existing = timelines.get(query);
  if (existing) return existing;
  const state: Timeline = {};
  timelines.set(query, state);
  return state;
}

export function bindPartyRecovery(cache: QueryClient, partyId: string, reconcile: () => void) {
  const query = cache.getQueryCache().find({ queryKey: partyKeys.detail(partyId) });
  if (!query) return;
  const state = timeline(query);
  state.reconcile = reconcile;
  return () => {
    if (state.reconcile === reconcile) delete state.reconcile;
  };
}

/** Late failures after departure must not restart recovery. */
export function reconcileParty(cache: QueryClient, partyId: string) {
  const query = cache.getQueryCache().find({ queryKey: partyKeys.detail(partyId), exact: true });
  if (query) timelines.get(query)?.reconcile?.();
}

export function retirePartySnapshots(cache: QueryClient, partyId: string) {
  const query = cache.getQueryCache().find({ queryKey: partyKeys.detail(partyId) });
  if (!query) return;
  timelines.delete(query);
}

export async function applyLobbyAction(
  cache: QueryClient,
  partyId: string,
  intent: Intent,
  request: () => Promise<PartyDetail>,
) {
  const queryKey = partyKeys.detail(partyId);
  const query = cache.getQueryCache().find({ queryKey });
  const state = query && timeline(query);
  const action: PendingAction = {
    intent, fields: {}, observed: false,
    recovery: state?.read && intent !== "join" ? "ambiguous" : "none",
  };
  if (state) state.action = action;
  try {
    const snapshot = await request();
    void cache.invalidateQueries({ queryKey: partyKeys.lists });
    if (!query || !state || timelines.get(query) !== state || state.action !== action ||
        cache.getQueryCache().find({ queryKey }) !== query) {
      return snapshot;
    }
    delete state.action;
    if (action.recovery !== "none") {
      if (action.recovery === "ambiguous") {
        if (state.reconcile) state.reconcile();
        else void cache.refetchQueries({ queryKey, exact: true });
      }
      return cache.getQueryData<PartyDetail>(queryKey) ?? snapshot;
    }
    delete state.read;
    const detail = { ...snapshot, ...action.fields };
    cache.setQueryData(queryKey, detail);
    return detail;
  } finally {
    if (state?.action === action) delete state.action;
  }
}

export function applyPartyEvent(cache: QueryClient, partyId: string, event: DetailEvent, viewerId: string) {
  const queryKey = partyKeys.detail(partyId);
  const query = cache.getQueryCache().find({ queryKey });
  const fields: RoomFields = { transport: event.transport };
  if (event.event === "party.updated") {
    fields.state = event.state;
    fields.seats = event.seats;
  } else if (event.event === "party.live") {
    fields.state = "live";
  }
  // Record delivery even when structural sharing makes the event a cache
  // no-op. The older server snapshot may still disagree with that field.
  const state = query && timelines.get(query);
  if (state?.read) Object.assign(state.read, fields);
  const action = state?.action;
  if (action) {
    Object.assign(action.fields, fields);
    const seat = fields.seats?.find((s) => s.user_id === viewerId);
    const intent = action.intent;
    action.observed ||= intent === "start" ? fields.state === "live"
      : intent === "join" ? !!seat : seat?.ready === intent.ready;
  }
  cache.setQueryData<PartyDetail>(queryKey, (prev) => prev && { ...prev, ...fields });
}

/** A newer GET supersedes the whole read. SSE only supersedes the fields
 * it carries, leaving unrelated seat and chat backfill available. */
export async function fetchPartyDetail(cache: QueryClient, partyId: string, signal: AbortSignal) {
  const queryKey = partyKeys.detail(partyId);
  const query = cache.getQueryCache().find({ queryKey });
  if (!query) return;
  const patch: RoomFields = {};
  const state = timeline(query);
  state.read = patch;
  if (state.action) state.action.recovery = state.action.observed ? "after-echo" : "ambiguous";
  const current = () => !signal.aborted && timelines.get(query) === state && state.read === patch &&
    cache.getQueryCache().find({ queryKey }) === query;
  try {
    const snapshot = assertOk(await client.party.parties.getById.get(partyId, { signal }));
    if (!current()) return;
    const ring = snapshot.recent_chat;
    if (ring.length) {
      const last = ring[ring.length - 1].id;
      cache.setQueryData(partyKeys.chat(partyId), (prev?: PartyChatMessage[]) => {
        const newer = (prev ?? []).filter((message) => message.id > last);
        return [...ring, ...newer].slice(-PARTY_CHAT_CACHE_MAX);
      });
    }
    return { ...snapshot, ...patch };
  } catch (error) {
    if (current()) throw error;
  } finally {
    if (state.read === patch) delete state.read;
  }
}

/** `refetchInterval` is observer-scoped, so a parked live lobby can poll
 *  without making the player or any other observer poll too. */
export function usePartyDetail(
  partyId: string,
  options?: {
    refetchInterval?:
      | number
      | false
      | ((query: { state: { data?: PartyDetail; error?: unknown } }) => number | false);
  },
) {
  return useQuery({
    queryKey: partyKeys.detail(partyId),
    queryFn: async ({ client: cache, signal }) => {
      const snapshot = await fetchPartyDetail(cache, partyId, signal).catch((error: unknown) => {
        // A query refetch can supersede an in-flight reconnect. If that
        // newer read fails, hand retry ownership back to the live room.
        if (!signal.aborted) reconcileParty(cache, partyId);
        throw error;
      });
      // Only a cached seat can arm a stream during discovery. If that stream
      // retired this GET, retain the authoritative row instead of reverting it.
      const detail = snapshot ?? cache.getQueryData<PartyDetail>(partyKeys.detail(partyId));
      if (!detail) throw new Error("Party discovery retired");
      return detail;
    },
    enabled: partyId.length > 0,
    retry: false,
    refetchInterval: options?.refetchInterval ?? false,
    // Live updates come over the SSE; a focus refetch would only race them.
    refetchOnWindowFocus: false,
  });
}
