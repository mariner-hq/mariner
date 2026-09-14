/**
 * Compound-browse data hooks — every listing surface reads through one of
 * these, so the request shape and pagination behavior never drift.
 */

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { browseKeys } from "@/lib/query-keys";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import type { LibraryItemResponse } from "@/lib/library-item";
import type { components } from "@/types/api";
import { parseSortList, sortToken, toFilterNode, type FilterParams } from "@/lib/browse-model";

type BrowseScopeRequest = components["schemas"]["BrowseScopeRequest"];

/** Page size for every browse grid. */
export const BROWSE_PAGE_SIZE = 24;

/** Assemble the API request from the URL-backed sort/filter state. */
function browseRequest(
  scope: BrowseScopeRequest,
  sort: string,
  filters: FilterParams,
  offset: number,
) {
  return {
    scope,
    filter: toFilterNode(filters),
    sorts: parseSortList(sort).map(sortToken),
    offset,
    limit: BROWSE_PAGE_SIZE,
  };
}

/**
 * Structured entries (movies/music/TV with their subtrees) for a scope,
 * server-sorted and server-filtered with local offset accumulation.
 */
export function useBrowseEntries(scope: BrowseScopeRequest, sort: string, filters: FilterParams) {
  const scopeId = scope.id ?? "";
  return usePaginatedQuery<LibraryItemResponse>({
    queryKey: browseKeys.entries(scope.kind, scopeId, sort, filters),
    // A scoped query has nothing to ask for until its id resolves.
    enabled: scope.kind === "all" || scopeId.length > 0,
    pageSize: BROWSE_PAGE_SIZE,
    queryFn: async (offset) => {
      const page = assertOk(
        await client.browse.list.post(browseRequest(scope, sort, filters, offset)),
      );
      return { items: page.items, total: page.total, offset: page.offset };
    },
  });
}

/**
 * The viewer's favorited items — flat `ItemResponse` entries (episodes
 * included), server-sorted and server-filtered.
 */
export function useBrowseFavorites(sort: string, filters: FilterParams) {
  return usePaginatedQuery<components["schemas"]["ItemResponse"]>({
    queryKey: browseKeys.favorites(sort, filters),
    enabled: true,
    pageSize: BROWSE_PAGE_SIZE,
    queryFn: async (offset) => {
      const page = assertOk(
        await client.browse.favorites.post(
          browseRequest({ kind: "favorites" }, sort, filters, offset),
        ),
      );
      return { items: page.items, total: page.total, offset: page.offset };
    },
  });
}
