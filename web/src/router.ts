import { createRouter } from "@tanstack/react-router";
import { parseSearch, stringifySearch } from "@/lib/search-serialization";
import { activityRoute } from "@/routes/activity.routes";
import { adminQueueRoute, adminRequestsRoute, adminRoute, adminScanRoute, adminSharesRoute, adminStorageRoute, adminSyncRoute, adminTasksRoute, adminUserDetailRoute, adminUsersRoute, adminBackupRoute, adminDevicesRoute, adminDuplicatesRoute, adminHealthRoute, adminImportRoute, adminLibrariesRoute, adminLibraryFormRoute, adminWebhooksRoute, adminAppearanceRoute, settingsRoute, settingsSimpleRoute } from "@/routes/admin.routes";
import { connectRoute, loginRoute, registerRoute } from "@/routes/auth.routes";
import { collectionDetailRoute, collectionsRoute, playlistBuilderRoute, smartPlaylistDetailRoute, smartPlaylistEditRoute } from "@/routes/collections.routes";
import { downloadsRoute } from "@/routes/downloads.routes";
import { errorPatternsRoute, forbiddenRoute, languageRoute, notFoundRoute, offlineRoute, rootNotFoundRoute, serverErrorRoute } from "@/routes/errors.routes";
import { guestLibraryRoute, guestSeasonRoute, guestShareRoute, guestShowRoute, guestWatchRoute } from "@/routes/guest.routes";
import { authGuardRoute, rootRoute, shellRoute } from "@/routes/layout.routes";
import { aboutRoute, changelogRoute, donateRoute, roadmapRoute, setupRoute } from "@/routes/meta.routes";
import { partyRoute, remoteRoute } from "@/routes/party.routes";
import { playerRoute } from "@/routes/player.routes";
import { albumRoute, artistRoute, musicRoute } from "@/routes/music.routes";
import { profileRoute } from "@/routes/profile.routes";
import { favoritesRoute, genreRoute, genresListRoute, homeRoute, itemRoute, libraryRoute, personRoute, peopleListRoute, searchRoute, seasonRoute, showRoute } from "@/routes/browse.routes";

// Route definitions live per user flow in routes/*.routes.ts; this file only
// composes them (code-based routing, no routeTree.gen.ts codegen).
const routeTree = rootRoute.addChildren([
  authGuardRoute.addChildren([
    connectRoute,
    shellRoute.addChildren([
      homeRoute,
      musicRoute,
      artistRoute,
      albumRoute,
      libraryRoute,
      itemRoute,
      showRoute,
      seasonRoute,
      personRoute,
      genreRoute,
      searchRoute,
      favoritesRoute,
      genresListRoute,
      peopleListRoute,
      collectionsRoute,
      playlistBuilderRoute,
      collectionDetailRoute,
      smartPlaylistDetailRoute,
      smartPlaylistEditRoute,
      activityRoute,
      downloadsRoute,
      partyRoute,
      profileRoute,
      notFoundRoute,
      adminRoute,
      adminUsersRoute,
      adminUserDetailRoute,
      adminLibrariesRoute,
      adminLibraryFormRoute,
      adminScanRoute,
      adminStorageRoute,
      adminBackupRoute,
      adminDuplicatesRoute,
      adminImportRoute,
      settingsRoute,
      settingsSimpleRoute,
      adminWebhooksRoute,
      adminDevicesRoute,
      adminTasksRoute,
      adminQueueRoute,
      adminHealthRoute,
      adminSyncRoute,
      adminSharesRoute,
      adminRequestsRoute,
      adminAppearanceRoute,
    ]),
    playerRoute,
    remoteRoute,
  ]),
  loginRoute,
  registerRoute,
  guestShareRoute,
  guestLibraryRoute,
  guestShowRoute,
  guestSeasonRoute,
  guestWatchRoute,
  setupRoute,
  donateRoute,
  changelogRoute,
  roadmapRoute,
  aboutRoute,
  forbiddenRoute,
  serverErrorRoute,
  offlineRoute,
  errorPatternsRoute,
  languageRoute,
  rootNotFoundRoute,
]);

export const router = createRouter({ routeTree, parseSearch, stringifySearch, scrollRestoration: true });

// Registers the router so `to: "/login"` etc. are compile-checked.
declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
