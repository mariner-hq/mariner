import { createRoute, stripSearchParams } from "@tanstack/react-router";
import { FavoritesPage } from "@/pages/browse/FavoritesPage";
import { GenresListPage } from "@/pages/browse/GenresListPage";
import { PeopleListPage } from "@/pages/browse/PeopleListPage";
import { ItemDetailPage } from "@/pages/browse/ItemDetailPage";
import { LibraryPage } from "@/pages/browse/LibraryPage";
import { SearchPage } from "@/pages/browse/SearchPage";
import { ShowDetailPage } from "@/pages/browse/ShowDetailPage";
import { SeasonPage } from "@/pages/browse/SeasonPage";
import { PersonPage } from "@/pages/browse/PersonPage";
import { GenrePage } from "@/pages/browse/GenrePage";
import { HomePage } from "@/pages/shell/HomePage";
import { shellRoute } from "./layout.routes";
import { isMediaFilter, isViewMode, type MediaFilter } from "@/lib/constants";
import { browseSearchDefaults, validateBrowseSearch } from "@/lib/browse-search";
import { RECENT_SORT, DEFAULT_SORT } from "@/lib/browse-model";
import { PEOPLE_DEFAULT_SORT } from "@/lib/people-sort";

// Browsing flows (designs areas 03-06: home, library & browse, item detail, search).
export const homeRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/",
  component: HomePage,
});

export const libraryRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/library",
  validateSearch: (search: Record<string, unknown>) => ({
    // Empty default = "the first library" — the page resolves libraries[0]
    // (never a fixture id baked into the router, so the swap can't point at
    // a library that no longer exists).
    library: typeof search.library === "string" ? search.library : "",
    ...validateBrowseSearch(search, RECENT_SORT),
  }),
  // Only the state in use reaches the URL: the first filter click must not
  // materialize `library=&sort=added_desc&view=grid` alongside it.
  search: { middlewares: [stripSearchParams({ ...browseSearchDefaults(RECENT_SORT), library: "" })] },
  component: LibraryPage,
});

export const itemRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/item/$id",
  component: ItemDetailPage,
});

export const showRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/show/$id",
  component: ShowDetailPage,
});

export const seasonRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/season/$id",
  component: SeasonPage,
});

export const personRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/person/$id",
  validateSearch: (search: Record<string, unknown>) => validateBrowseSearch(search, DEFAULT_SORT),
  search: { middlewares: [stripSearchParams(browseSearchDefaults(DEFAULT_SORT))] },
  component: PersonPage,
});

export const genreRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/genre/$id",
  validateSearch: (search: Record<string, unknown>) => validateBrowseSearch(search, DEFAULT_SORT),
  search: { middlewares: [stripSearchParams(browseSearchDefaults(DEFAULT_SORT))] },
  component: GenrePage,
});

export const searchRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/search",
  validateSearch: (search: Record<string, unknown>): { q: string; filter: MediaFilter } => ({
    q: typeof search.q === "string" ? search.q : "",
    filter: isMediaFilter(search.filter) ? search.filter : "all",
  }),
  component: SearchPage,
});

export const favoritesRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/favorites",
  validateSearch: (search: Record<string, unknown>) => validateBrowseSearch(search, RECENT_SORT),
  search: { middlewares: [stripSearchParams(browseSearchDefaults(RECENT_SORT))] },
  component: FavoritesPage,
});

export const genresListRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/genres",
  component: GenresListPage,
});

export const peopleListRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/people",
  validateSearch: (search: Record<string, unknown>) => ({
    sort:
      typeof search.sort === "string" && search.sort.length > 0 ? search.sort : PEOPLE_DEFAULT_SORT,
    roles: typeof search.roles === "string" ? search.roles : "",
    view: isViewMode(search.view) ? search.view : "grid",
  }),
  search: { middlewares: [stripSearchParams({ sort: PEOPLE_DEFAULT_SORT, roles: "", view: "grid" })] },
  component: PeopleListPage,
});
