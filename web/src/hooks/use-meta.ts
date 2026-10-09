import { useQuery } from "@tanstack/react-query";
import { mockRoadmapReleases } from "@/lib/mock";
import { metaKeys } from "@/lib/query-keys";

/** Roadmap/changelog releases.
 *
 *  Mock-backed until the real release source lands (MAR-098 follow-up): the UI
 *  is written as a normal async query, so loading/error/empty states are
 *  already exercised and the swap only touches this query function. */
export function useRoadmapReleases() {
  return useQuery({
    queryKey: metaKeys.roadmap,
    queryFn: async () => mockRoadmapReleases,
  });
}
