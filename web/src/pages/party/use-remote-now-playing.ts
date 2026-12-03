import { useQuery } from "@tanstack/react-query";
import { mockRemoteNowPlaying } from "@/lib/mock";
import { partyKeys } from "@/lib/query-keys";

/** Now-playing card on the gesture remote; mock-backed until the remote work lands. */
export function useRemoteNowPlaying() {
  return useQuery({
    queryKey: partyKeys.remote,
    queryFn: async () => mockRemoteNowPlaying,
    initialData: mockRemoteNowPlaying,
  });
}
