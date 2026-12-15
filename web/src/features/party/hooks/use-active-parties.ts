import { useQuery } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { partyKeys } from "@/lib/query-keys";
import { PARTY_LIST_POLL_ACTIVE_MS, PARTY_LIST_POLL_MS } from "@/features/party/lib/party-constants";
import type { PartySummary } from "@/features/party/lib/party-types";

/** Visible-party list queries for the nav dropdown and item-page join
 *  affordance; polled while mounted (TanStack pauses unfocused tabs). */

export function useActiveParties(options?: { enabled?: boolean; refetchInterval?: number | false }) {
  return useQuery({
    queryKey: partyKeys.lists,
    enabled: options?.enabled,
    queryFn: async (): Promise<PartySummary[]> =>
      assertOk(await client.party.parties.get()),
    // 30 s when nothing is visible (discovery), 5 s while one is — a terminated
    // room must disappear promptly for users with no event channel.
    refetchInterval:
      options?.refetchInterval ??
      ((query) =>
        (query.state.data?.length ?? 0) > 0 ? PARTY_LIST_POLL_ACTIVE_MS : PARTY_LIST_POLL_MS),
    refetchIntervalInBackground: false,
  });
}

/** Active party for one item. The shell's indicator polls the shared list. */
export function usePartyForItem(itemId: string): PartySummary | null {
  const { data } = useActiveParties({ enabled: itemId.length > 0, refetchInterval: false });
  if (!itemId) return null;
  return data?.find((party) => party.item_id === itemId) ?? null;
}
