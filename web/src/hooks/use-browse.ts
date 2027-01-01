/** Compound-browse data hooks: every listing surface reads through one of
 *  these, so request shape and pagination never drift. */

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { browseKeys } from "@/lib/query-keys";
import { surfaces } from "@/lib/surfaces";
import { rowId, usePaginatedQuery } from "@/hooks/use-paginated-query";
import { entryId, type LibraryItemResponse } from "@/lib/library-item";
import type { components } from "@/types/api";
import { parseSortList, sortToken, toFilterNode, type FilterParams } from "@/lib/browse-model";

type BrowseScopeRequest = components["schemas"]["BrowseScopeRequest"];

export const BROWSE_PAGE_SIZE = 24;

function browseRequest(
  scope: BrowseScopeRequest,
  sort: string,
  filters: FilterParams,
  offset: number,
  cursor?: string,
) {
  // Mixed listings must exclude hidden kinds before pagination so counts
  // and page boundaries agree with the visible cards.
  const mixed = scope.kind !== "library" && scope.kind !== "all";
  const excluded = new Set(filters.kind_not_in?.split(","));
  if (mixed && !surfaces.music) excluded.add("music");
  return {
    scope,
    filter: toFilterNode(excluded.size ? { ...filters, kind_not_in: [...excluded].join(",") } : filters),
    sorts: parseSortList(sort).map(sortToken),
    ...(cursor ? { cursor } : { offset }),
    limit: BROWSE_PAGE_SIZE,
  };
}

/** Structured summary entries (movies/music/TV with episode counts) for a
 *  scope, server-sorted and filtered with cursor or offset continuation. */
export function useBrowseEntries(scope: BrowseScopeRequest, sort: string, filters: FilterParams, visit?: string) {
  const scopeId = scope.id ?? "";
  return usePaginatedQuery<LibraryItemResponse>({
    visit,
    queryKey: browseKeys.entries(scope.kind, scopeId, sort, filters),
    // A scoped query has nothing to ask for until its id resolves.
    enabled: scope.kind === "all" || scopeId.length > 0,
    identity: entryId,
    queryFn: async (offset, cursor, signal) => {
      const page = assertOk(
        await client.browse.list.post(browseRequest(scope, sort, filters, offset, cursor), { signal }),
      );
      return page;
    },
  });
}

/** The viewer's favorited items — flat summary entries (episodes included),
 *  server-sorted and filtered. */
export function useBrowseFavorites(sort: string, filters: FilterParams, visit?: string) {
  return usePaginatedQuery<components["schemas"]["ItemSummaryResponse"]>({
    visit,
    queryKey: browseKeys.favorites(sort, filters),
    enabled: true,
    identity: rowId,
    queryFn: async (offset, cursor, signal) => {
      const page = assertOk(
        await client.browse.favorites.post(
          browseRequest({ kind: "favorites" }, sort, filters, offset, cursor), { signal },
        ),
      );
      return page;
    },
  });
}
