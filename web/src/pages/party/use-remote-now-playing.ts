import { useQuery } from "@tanstack/react-query";
import { mockRemoteNowPlaying } from "@/lib/mock";
import { partyKeys } from "@/lib/query-keys";

/** Now-playing card on the gesture remote (designs area 17). Mock-backed
 *  until the remote/gesture work lands (MAR-083). */
export function useRemoteNowPlaying() {
  return useQuery({
    queryKey: partyKeys.remote,
    queryFn: async () => mockRemoteNowPlaying,
    initialData: mockRemoteNowPlaying,
  });
}
