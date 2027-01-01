import { rowId, usePaginatedQuery } from "@/hooks/use-paginated-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { playerKeys, showKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type Page = components["schemas"]["PaginatedItemsResponse"];

export function isPlayableEpisode(item: Page["items"][number]) {
  return item.missing_since == null && item.episode_number != null;
}

export function useSeasonPages(seasonId: string, surface: "catalog" | "player", visit?: string) {
  const player = surface === "player";
  return usePaginatedQuery<Page["items"][number], Page>({
    queryKey: player ? playerKeys.episodes(seasonId) : showKeys.seasonItems(seasonId),
    enabled: Boolean(seasonId),
    visit,
    identity: rowId,
    visible: player ? isPlayableEpisode : undefined,
    queryFn: async (offset, _cursor, signal) =>
      assertOk(await client.shows.seasons.items.get(seasonId, player
        ? { offset, limit: 50, presentable_only: true }
        : { offset, limit: 100 }, { signal })),
  });
}
