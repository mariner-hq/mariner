import { useQueryClient } from "@tanstack/react-query";

import { useSseEvents } from "@/hooks/use-event-source";
import { PARTY_PRESENCE_EVENT_NAMES } from "@/features/party/lib/party-types";
import { partyKeys } from "@/lib/query-keys";

/**
 * Party presence lifecycle sync: the server publishes
 * `party.created` / `party.ended` on the viewer-scoped `/api/v1/events` feed
 * when a room appears or is torn down. Non-members have no per-party room
 * channel, so this is how the nav indicator and the item-page join affordance
 * learn a party appeared/disappeared near-instantly instead of waiting for
 * the visible-party poll. The poll stays as a backstop (event gaps, reconnect
 * windows). Mounted once in the app shell; the payloads are presence-only and
 * deliberately unread here — the shared list query refetches the summaries.
 */
export function usePartyPresenceSync(): void {
  const queryClient = useQueryClient();
  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: partyKeys.lists });
  };
  useSseEvents(PARTY_PRESENCE_EVENT_NAMES, invalidate, invalidate);
}
