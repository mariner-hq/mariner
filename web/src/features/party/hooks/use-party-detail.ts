import { useQuery } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { partyKeys } from "@/lib/query-keys";
import type { PartyDetail } from "@/features/party/lib/party-types";

/**
 * Party detail fetch + cache helper: the initial snapshot and reconnect
 * refresh; live updates merge into the same key, except a live-room lobby
 * that passes `refetchInterval` because it does not open the SSE.
 */

export async function fetchPartyDetail(partyId: string): Promise<PartyDetail> {
  return assertOk(await client.party.parties.getById.get(partyId));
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
    queryFn: () => fetchPartyDetail(partyId),
    enabled: partyId.length > 0,
    retry: false,
    refetchInterval: options?.refetchInterval ?? false,
    // Live updates come over the SSE; a focus refetch would only race them.
    refetchOnWindowFocus: false,
  });
}
