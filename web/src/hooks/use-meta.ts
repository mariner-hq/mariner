import { useQuery } from "@tanstack/react-query";
import { mockRoadmapReleases } from "@/lib/mock";
import { metaKeys } from "@/lib/query-keys";

export function useRoadmapReleases() {
  return useQuery({
    queryKey: metaKeys.roadmap,
    queryFn: async () => mockRoadmapReleases,
    initialData: mockRoadmapReleases,
  });
}
