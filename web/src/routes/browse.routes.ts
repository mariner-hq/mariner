import { createRoute } from "@tanstack/react-router";
import { FavoritesPage } from "@/pages/browse/FavoritesPage";
import { ItemDetailPage } from "@/pages/browse/ItemDetailPage";
import { LibraryPage } from "@/pages/browse/LibraryPage";
import { SearchPage } from "@/pages/browse/SearchPage";
import { HomePage } from "@/pages/shell/HomePage";
import { shellRoute } from "./layout.routes";
import { isMediaFilter, type MediaFilter, type SortMode } from "@/lib/constants";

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
    // Empty default = "the first library" — the page resolves libraries[0]
    // (never a fixture id baked into the router, so the swap can't point at
    // a library that no longer exists).
    library: typeof search.library === "string" ? search.library : "",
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
  validateSearch: (search: Record<string, unknown>): { q: string; filter: MediaFilter } => ({
    q: typeof search.q === "string" ? search.q : "",
    filter: isMediaFilter(search.filter) ? search.filter : "all",
  }),
  component: SearchPage,
});

export const favoritesRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/favorites",
  component: FavoritesPage,
});
