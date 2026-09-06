import { useQuery } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { partyKeys } from "@/lib/query-keys";
import { PARTY_LIST_POLL_ACTIVE_MS, PARTY_LIST_POLL_MS } from "@/features/party/lib/party-constants";
import type { PartySummary } from "@/features/party/lib/party-types";

/**
 * Visible-party list queries (MAR-049) — the nav dropdown and the item-page
 * "join" affordance. Polled while mounted (in-memory rooms; cheap), and the
 * poll is visibility-aware (TanStack pauses intervals for unfocused tabs).
 */

export function useActiveParties(options?: { refetchInterval?: number | false }) {
  return useQuery({
    queryKey: partyKeys.lists,
    queryFn: async (): Promise<PartySummary[]> =>
      assertOk(await client.party.parties.get()),
    // Data-dependent cadence: 30 s while nothing is visible (discovery), 5 s
    // while a party IS — a terminated room must disappear from the nav
    // indicator and the item-page affordance promptly for users who have no
    // event channel (MAR-049). Computed from the query state so every
    // observer of the shared key agrees.
    refetchInterval:
      options?.refetchInterval ??
      ((query) =>
        (query.state.data?.length ?? 0) > 0 ? PARTY_LIST_POLL_ACTIVE_MS : PARTY_LIST_POLL_MS),
    refetchIntervalInBackground: false,
  });
}

/** Active party for one item, if any (the list carries item_id — the join
 *  affordance keys off it). */
export function usePartyForItem(itemId: string): PartySummary | null {
  const { data } = useActiveParties();
  if (!itemId) return null;
  return data?.find((party) => party.item_id === itemId) ?? null;
}
