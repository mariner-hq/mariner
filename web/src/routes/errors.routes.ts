import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { ServerErrorPage } from "@/pages/errors/ServerErrorPage";
import { rootRoute, shellRoute } from "./layout.routes";

// Error, offline & accessibility demo pages. All lazy except ServerErrorPage,
// the root errorComponent, which must be available without a chunk fetch.

const NotFoundPage = lazyPage(() => import("@/pages/errors/NotFoundPage").then((m) => ({ default: m.NotFoundPage })));
const ForbiddenPage = lazyPage(() => import("@/pages/errors/ForbiddenPage").then((m) => ({ default: m.ForbiddenPage })));
const OfflinePage = lazyPage(() => import("@/pages/errors/OfflinePage").then((m) => ({ default: m.OfflinePage })));
const ErrorPatternsPage = lazyPage(() => import("@/pages/errors/ErrorPatternsPage").then((m) => ({ default: m.ErrorPatternsPage })));
const LanguagePage = lazyPage(() => import("@/pages/errors/LanguagePage").then((m) => ({ default: m.LanguagePage })));

export const notFoundRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/$",
  component: NotFoundPage,
});

// Root-level catch-all: unknown paths outside the shell get the 404 page, not
// the server-error page (which is reserved for render errors).
export const rootNotFoundRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/$",
  component: NotFoundPage,
});

export const forbiddenRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/403",
  component: ForbiddenPage,
});

export const serverErrorRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/500",
  component: ServerErrorPage,
});

export const offlineRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/offline",
  component: OfflinePage,
});

export const errorPatternsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/demos/errors",
  component: ErrorPatternsPage,
});

export const languageRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/demos/language",
  component: LanguagePage,
});
