/**
 * URL search-param schema for browse surfaces (ADR-040/057).
 *
 * A route's `validateSearch` merges these fields with its own page-specific
 * ones; every field is validated at the boundary, never trusted. Filters are
 * not one key but one plain param per clause (`year_gte=2010`), so they are
 * spread in directly and a listing URL stays readable and shareable.
 */

import { isViewMode, type ViewMode } from "@/lib/constants";
import { DEFAULT_SORT, filterParams, serializeSortList, type FilterParams, type SortKey } from "./browse-model";

/** The page state of a browse surface; filter clauses ride alongside it. */
export type BrowseSearchState = {
  /** Serialized ordered sort keys (`rating_desc,title_asc`). */
  sort: string;
  /** Grid or list. */
  view: ViewMode;
} & FilterParams;

/** The default browse search state — used by links that enter a browse route
 *  without carrying state (e.g. a genre chip from an item page). */
export const DEFAULT_BROWSE_SEARCH = {
  sort: serializeSortList(DEFAULT_SORT),
  view: "grid" as const,
};

/**
 * The defaults a browse surface falls back to. Passed to the route's
 * `stripSearchParams` middleware so a navigation only writes the state
 * actually in use into the URL — adding one filter must not materialize
 * `sort` and `view` along with it. Filter clauses have no default (absent
 * means unfiltered), so they are never stripped.
 */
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

/** Whether any filter clause is active. */
export function hasFilters(filters: FilterParams): boolean {
  return Object.keys(filters).length > 0;
}

/** The state every browse surface navigates with. */
export interface BrowseNavigation {
  sort: string;
  view: ViewMode;
  filters: FilterParams;
}

/**
 * Merge a patch into a surface's browse state. Pure and total, so every page's
 * `navigateBrowse` is the same three lines instead of six near-copies.
 */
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

/**
 * The grid-loading predicate shared by every listing surface: the accumulator
 * is empty while a page for the current query is still on its way. Sibling
 * pages must render the toolbar and swap only the grid, never the whole page.
 */
export function gridIsLoading(
  itemCount: number,
  state: { isLoading: boolean; isFetching: boolean; total: number },
): boolean {
  return itemCount === 0 && (state.isLoading || state.isFetching || state.total > 0);
}
