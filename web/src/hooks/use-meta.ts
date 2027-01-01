import { useQuery } from "@tanstack/react-query";
import { metaKeys } from "@/lib/query-keys";

export function useChangelog() {
  return useQuery({
    queryKey: metaKeys.changelog,
    // The local server can be reachable even when the browser reports offline.
    networkMode: "always",
    staleTime: Infinity,
    queryFn: async () => (await import("virtual:release-history")).default,
  });
}
