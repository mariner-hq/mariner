import { createRoute } from "@tanstack/react-router";
import { FavoritesPage } from "@/pages/browse/FavoritesPage";
import { ItemDetailPage } from "@/pages/browse/ItemDetailPage";
import { LibraryPage } from "@/pages/browse/LibraryPage";
import { SearchPage } from "@/pages/browse/SearchPage";
import { HomePage } from "@/pages/shell/HomePage";
import { shellRoute } from "./layout.routes";

/** Sort modes for the library grid — URL-persistent (validateSearch below). */
export type SortMode = "recent" | "title" | "year";

// Browsing flows (designs areas 03-06: home, library & browse, item detail, search).
export const homeRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/",
  component: HomePage,
});

export const libraryRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/library",
  validateSearch: (search: Record<string, unknown>): { library: string; sort: SortMode; view: "grid" | "list" } => ({
    library: typeof search.library === "string" ? search.library : "lib-movies",
    sort: search.sort === "recent" || search.sort === "title" || search.sort === "year" ? search.sort : "recent",
    view: search.view === "list" ? "list" : "grid",
  }),
  component: LibraryPage,
});

export const itemRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/item/$id",
  component: ItemDetailPage,
});

export const searchRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/search",
  validateSearch: (search: Record<string, unknown>): { q: string; filter: "all" | "movie" | "tv" | "music" } => ({
    q: typeof search.q === "string" ? search.q : "",
    filter:
      search.filter === "movie" || search.filter === "tv" || search.filter === "music" ? search.filter : "all",
  }),
  component: SearchPage,
});

export const favoritesRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/favorites",
  component: FavoritesPage,
});
