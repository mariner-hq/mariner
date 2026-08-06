import { useQuery } from "@tanstack/react-query";
import { mockParty, mockRemoteNowPlaying } from "@/lib/mock";
import { partyKeys } from "@/lib/query-keys";

/** Watch-together session context (ready-check + synced cards). */
export function usePartyContext() {
  return useQuery({
    queryKey: partyKeys.context,
    queryFn: async () => mockParty,
    initialData: mockParty,
  });
}

/** Now-playing card on the gesture remote. */
export function useRemoteNowPlaying() {
  return useQuery({
    queryKey: partyKeys.remote,
    queryFn: async () => mockRemoteNowPlaying,
    initialData: mockRemoteNowPlaying,
  });
}
