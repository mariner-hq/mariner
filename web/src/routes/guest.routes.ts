import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { rootRoute } from "./layout.routes";

// Token-scoped guest access — public, no session.
// Rarely visited — lazy-loaded.
const GuestSharePage = lazyPage(() => import("@/pages/guest/GuestSharePage").then((m) => ({ default: m.GuestSharePage })));
const GuestLibraryPage = lazyPage(() => import("@/pages/guest/GuestLibraryPage").then((m) => ({ default: m.GuestLibraryPage })));
const GuestPlayer = lazyPage(() => import("@/features/guest/GuestPlayer").then((m) => ({ default: m.GuestPlayer })));

export const guestShareRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/share/$token",
  component: GuestSharePage,
});

/** Server-scoped tokens browse one chosen library. */
export const guestLibraryRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/share/$token/library/$libraryId",
  component: GuestLibraryPage,
});

/** Token-scoped playback — full-bleed, no shell, no session. */
export const guestWatchRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/share/$token/watch/$id",
  component: GuestPlayer,
});
