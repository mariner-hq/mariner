import { useQueryClient } from "@tanstack/react-query";

import { useSseEvents } from "@/hooks/use-event-source";
import { PARTY_PRESENCE_EVENT_NAMES } from "@/features/party/lib/party-types";
import { partyKeys } from "@/lib/query-keys";

/**
 * Party presence lifecycle sync: invalidates the visible-party list when the
 * server publishes `party.created` / `party.ended` on the viewer-scoped
 * `/api/v1/events` feed. Mounted once in the app shell; the payloads are
 * deliberately unread here — the shared list query refetches the summaries.
 */
export function usePartyPresenceSync(): void {
  const queryClient = useQueryClient();
  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: partyKeys.lists });
  };
  useSseEvents(PARTY_PRESENCE_EVENT_NAMES, invalidate, invalidate);
}
