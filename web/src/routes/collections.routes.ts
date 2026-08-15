import { createRoute } from "@tanstack/react-router";
import { CollectionDetailPage } from "@/pages/collections/CollectionDetailPage";
import { CollectionsPage } from "@/pages/collections/CollectionsPage";
import { SmartPlaylistBuilderPage } from "@/pages/collections/SmartPlaylistBuilderPage";
import { SmartPlaylistDetailPage } from "@/pages/collections/SmartPlaylistDetailPage";
import { shellRoute } from "./layout.routes";

// Collections & smart playlists (designs area 08).
export const collectionsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/collections",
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
  component: CollectionDetailPage,
});

export const smartPlaylistDetailRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/smart-playlists/$id",
  component: SmartPlaylistDetailPage,
});
