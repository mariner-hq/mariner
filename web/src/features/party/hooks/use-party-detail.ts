import { useQuery } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { partyKeys } from "@/lib/query-keys";
import type { PartyDetail } from "@/features/party/lib/party-types";

/**
 * Party detail fetch + cache helper. The detail row is the lobby's snapshot;
 * `use-party-room` merges live room events into the same cache key, so this
 * query is the initial snapshot plus reconnect refresh — never a poller,
 * except the live-room lobby's observer-scoped `refetchInterval`.
 */

export async function fetchPartyDetail(partyId: string): Promise<PartyDetail> {
  return assertOk(await client.party.parties.getById.get(partyId));
}

/** Options for the detail query — `refetchInterval` is observer-scoped, so a
 *  parked live lobby can poll the shared detail row without making the player
 *  (or any other observer) poll too. The interval may read the query's own
 *  data (same pattern as `useActiveParties`), so it can react to the room
 *  flipping live without a self-referential render value. */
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
    queryFn: () => fetchPartyDetail(partyId),
    enabled: partyId.length > 0,
    retry: false,
    refetchInterval: options?.refetchInterval ?? false,
    // Live updates come over the room SSE; a window-focus refetch would only
    // race the merged events (same stance as the player's session-scoped
    // queries).
    refetchOnWindowFocus: false,
  });
}
