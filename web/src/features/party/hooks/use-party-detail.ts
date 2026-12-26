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

// Mount discovery and stream refreshes share the same query, even when
// initiated by different observers. Keep one patch each for the latest GET
// and lobby action, never a heartbeat log or ids surviving a cache reset.
const reads = new WeakMap<Query, RoomFields>();
const actions = new WeakMap<Query, RoomFields>();

export function retirePartySnapshots(cache: QueryClient, partyId: string) {
  const query = cache.getQueryCache().find({ queryKey: partyKeys.detail(partyId) });
  if (!query) return;
  reads.delete(query);
  actions.delete(query);
}

/** Join/ready/start also return snapshots. Preserve events delivered while
 * awaiting the POST, then protect the accepted action from an outstanding GET. */
export async function applyLobbyAction(cache: QueryClient, partyId: string, request: () => Promise<PartyDetail>) {
  const queryKey = partyKeys.detail(partyId);
  const query = cache.getQueryCache().find({ queryKey });
  const patch: RoomFields = {};
  if (query) actions.set(query, patch);
  try {
    const snapshot = await request();
    void cache.invalidateQueries({ queryKey: partyKeys.lists });
    if (!query || actions.get(query) !== patch || cache.getQueryCache().find({ queryKey }) !== query) {
      return snapshot;
    }
    const detail = { ...snapshot, ...patch };
    const read = reads.get(query);
    if (read) Object.assign(read, { state: detail.state, seats: detail.seats, transport: detail.transport });
    cache.setQueryData(queryKey, detail);
    return detail;
  } finally {
    if (query && actions.get(query) === patch) actions.delete(query);
  }
}

export function applyPartyEvent(cache: QueryClient, partyId: string, event: DetailEvent) {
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
  if (query) {
    const read = reads.get(query);
    const action = actions.get(query);
    if (read) Object.assign(read, fields);
    if (action) Object.assign(action, fields);
  }
  cache.setQueryData<PartyDetail>(queryKey, (prev) => prev && { ...prev, ...fields });
}

/** A newer GET supersedes the whole read. SSE only supersedes the fields
 * it carries, leaving unrelated seat and chat backfill available. */
export async function fetchPartyDetail(cache: QueryClient, partyId: string, isCurrent: () => boolean) {
  const queryKey = partyKeys.detail(partyId);
  const query = cache.getQueryCache().find({ queryKey });
  if (!query) return;
  const patch: RoomFields = {};
  reads.set(query, patch);
  const current = () => isCurrent() && reads.get(query) === patch &&
    cache.getQueryCache().find({ queryKey }) === query;
  try {
    const snapshot = assertOk(await client.party.parties.getById.get(partyId));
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
    if (reads.get(query) === patch) reads.delete(query);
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
      const snapshot = await fetchPartyDetail(cache, partyId, () => !signal.aborted);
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
