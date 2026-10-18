import { createRoute, stripSearchParams } from "@tanstack/react-router";
import { CollectionDetailPage } from "@/pages/collections/CollectionDetailPage";
import { CollectionsPage } from "@/pages/collections/CollectionsPage";
import { SmartPlaylistBuilderPage } from "@/pages/collections/SmartPlaylistBuilderPage";
import { SmartPlaylistDetailPage } from "@/pages/collections/SmartPlaylistDetailPage";
import { SmartPlaylistEditPage } from "@/pages/collections/SmartPlaylistEditPage";
import { shellRoute } from "./layout.routes";
import { isViewMode } from "@/lib/constants";
import { browseSearchDefaults, validateBrowseSearch } from "@/lib/browse-search";
import { DEFAULT_SORT } from "@/lib/browse-model";
import { COLLECTIONS_DEFAULT_SEARCH } from "@/pages/collections/collection-sort";

// Collections & smart playlists (designs area 08).
export const collectionsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/collections",
  validateSearch: (search: Record<string, unknown>) => ({
    sort:
      typeof search.sort === "string" && search.sort.length > 0
        ? search.sort
        : COLLECTIONS_DEFAULT_SEARCH.sort,
    view: isViewMode(search.view) ? search.view : COLLECTIONS_DEFAULT_SEARCH.view,
  }),
  search: {
    middlewares: [
      stripSearchParams({
        sort: COLLECTIONS_DEFAULT_SEARCH.sort,
        view: COLLECTIONS_DEFAULT_SEARCH.view,
      }),
    ],
  },
  component: CollectionsPage,
});

// Static segment outranks the `$id` param, so /collections/new is the builder.
export const playlistBuilderRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/collections/new",
  component: SmartPlaylistBuilderPage,
});

export const collectionDetailRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/collections/$id",
  validateSearch: (search: Record<string, unknown>) => validateBrowseSearch(search, DEFAULT_SORT),
  search: { middlewares: [stripSearchParams(browseSearchDefaults(DEFAULT_SORT))] },
  component: CollectionDetailPage,
});

export const smartPlaylistDetailRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/smart-playlists/$id",
  // A playlist's saved rules and sorts define its listing, so the URL carries
  // only the view override — never a sort/filter the page would ignore.
  validateSearch: (search: Record<string, unknown>) => ({
    view: isViewMode(search.view) ? search.view : "grid",
  }),
  search: { middlewares: [stripSearchParams({ view: "grid" })] },
  component: SmartPlaylistDetailPage,
});

// Edit reuses the builder; a static segment under `$id` cannot shadow the
// detail route.
export const smartPlaylistEditRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/smart-playlists/$id/edit",
  component: SmartPlaylistEditPage,
});
