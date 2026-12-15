/** URL search-param schema for browse surfaces; every field is validated at the boundary, never
 *  trusted. Filters are one plain param per clause (`year_gte=2010`), so a listing URL stays readable. */

import { isViewMode, type ViewMode } from "@/lib/constants";
import { DEFAULT_SORT, RECENT_SORT, filterParams, serializeSortList, type FilterParams, type SortKey } from "./browse-model";

export type BrowseSearchState = {
  /** Serialized ordered sort keys (`rating_desc,title_asc`). */
  sort: string;
  view: ViewMode;
} & FilterParams;

/** Used by links that enter a browse route without carrying state (e.g. a genre chip from an item page). */
export const DEFAULT_BROWSE_SEARCH = {
  sort: serializeSortList(DEFAULT_SORT),
  view: "grid" as const,
};

/** Passed to the route's `stripSearchParams` middleware so a navigation writes only the state in
 *  use — adding one filter must not materialize `sort` and `view`. Filter clauses have no default,
 *  so they are never stripped. */
export function browseSearchDefaults(defaultSort: SortKey[]): { sort: string; view: ViewMode } {
  return { sort: serializeSortList(defaultSort), view: "grid" };
}

/** Coerce unknown URL search into a valid browse state, applying defaults.
 *  Clause params that do not encode a valid clause are dropped, not trusted. */
export function validateBrowseSearch(
  search: Record<string, unknown>,
  defaultSort: SortKey[],
): BrowseSearchState {
  return {
    sort:
      typeof search.sort === "string" && search.sort.length > 0
        ? search.sort
        : serializeSortList(defaultSort),
    view: isViewMode(search.view) ? search.view : "grid",
    ...filterParams(search),
  };
}

export function hasFilters(filters: FilterParams): boolean {
  return Object.keys(filters).length > 0;
}

/** A desktop section spans all accessible libraries. The section, unlike a
 * removable filter chip, survives clearing filters and changing the view. */
export function validateLibrarySearch(search: Record<string, unknown>) {
  const section = search.section;
  const state = validateBrowseSearch(search, RECENT_SORT);
  if (section === "movie" || section === "tv") {
    const { kind_in: _include, kind_not_in: _exclude, ...rest } = state;
    return { ...rest, library: "", section };
  }
  return { ...state, library: typeof search.library === "string" ? search.library : "" };
}

export interface BrowseNavigation {
  sort: string;
  view: ViewMode;
  filters: FilterParams;
}

export function mergeBrowseState(
  current: BrowseNavigation,
  patch: Partial<BrowseNavigation>,
): BrowseNavigation {
  return {
    sort: patch.sort ?? current.sort,
    view: patch.view ?? current.view,
    filters: patch.filters ?? current.filters,
  };
}

/** The grid-loading predicate shared by every listing surface: the accumulator is empty while
 *  a page for the current query is still on its way. Sibling pages must render the toolbar and
 *  swap only the grid, never the whole page. */
export function gridIsLoading(
  itemCount: number,
  state: { isLoading: boolean; isFetching: boolean; total: number },
): boolean {
  return itemCount === 0 && (state.isLoading || state.isFetching || state.total > 0);
}
