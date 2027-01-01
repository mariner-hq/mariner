import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { rootRoute } from "./layout.routes";

// Token-scoped guest access — public, no session; rarely visited, so lazy-loaded.
const GuestSharePage = lazyPage(() => import("@/pages/guest/GuestSharePage").then((m) => ({ default: m.GuestSharePage })));
const GuestLibraryPage = lazyPage(() => import("@/pages/guest/GuestLibraryPage").then((m) => ({ default: m.GuestLibraryPage })));
const GuestShowPage = lazyPage(() => import("@/pages/guest/GuestShowPage").then((m) => ({ default: m.GuestShowPage })));
const GuestSeasonPage = lazyPage(() => import("@/pages/guest/GuestSeasonPage").then((m) => ({ default: m.GuestSeasonPage })));
const GuestPlayer = lazyPage(() => import("@/features/guest/GuestPlayer").then((m) => ({ default: m.GuestPlayer })));

function guestSearch(search: Record<string, unknown>): { q?: string } {
  return typeof search.q === "string" && search.q.length ? { q: search.q } : {};
}

export const guestShareRoute = createRoute({
  getParentRoute: () => rootRoute,
  validateSearch: guestSearch,
  path: "/share/$token",
  component: GuestSharePage,
});

/** Server-scoped tokens browse one chosen library. */
export const guestLibraryRoute = createRoute({
  getParentRoute: () => rootRoute,
  validateSearch: guestSearch,
  path: "/share/$token/library/$libraryId",
  component: GuestLibraryPage,
});

/** Show → season → episode browse for a shared TV library. */
export const guestShowRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/share/$token/show/$showId",
  component: GuestShowPage,
});

export const guestSeasonRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/share/$token/season/$seasonId",
  component: GuestSeasonPage,
});

/** Token-scoped playback — full-bleed, no shell, no session. */
export const guestWatchRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/share/$token/watch/$id",
  component: GuestPlayer,
});
