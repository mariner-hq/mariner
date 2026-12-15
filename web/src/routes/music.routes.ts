import { createRoute } from "@tanstack/react-router";
import { AlbumPage } from "@/features/music/AlbumPage";
import { ArtistPage } from "@/features/music/ArtistPage";
import { MusicPage } from "@/features/music/MusicPage";
import { shellRoute } from "./layout.routes";

export const musicRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/music",
  component: MusicPage,
});

export const artistRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/artist/$id",
  component: ArtistPage,
});

export const albumRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/album/$id",
  component: AlbumPage,
});
