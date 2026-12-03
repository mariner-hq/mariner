import { useQueryClient } from "@tanstack/react-query";

import { useSseEvents } from "@/hooks/use-event-source";
import { PARTY_PRESENCE_EVENT_NAMES } from "@/features/party/lib/party-types";
import { partyKeys } from "@/lib/query-keys";

/**
 * Party presence sync: the viewer feed's `party.created` / `party.ended`
 * refetch the visible-party list, with the poll as backstop. Mounted once in
 * the app shell; the payloads are deliberately unread.
 */
export function usePartyPresenceSync(): void {
  const queryClient = useQueryClient();
  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: partyKeys.lists });
  };
  useSseEvents(PARTY_PRESENCE_EVENT_NAMES, invalidate, invalidate);
}
