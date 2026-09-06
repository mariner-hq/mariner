import { Suspense } from "react";
import { createRootRoute, createRoute, Outlet } from "@tanstack/react-router";
import { RouteFallback } from "@/components/ui/RouteFallback";
import { AuthGuard } from "@/pages/auth/AuthGuard";
import { ServerErrorPage } from "@/pages/errors/ServerErrorPage";
import { AppShell } from "@/components/shell/AppShell";

// Structural parents for every user-flow route module (routes/*.routes.ts):
// root → auth-guard → shell. Kept in their own module so flow files can
// import the parents without a circular import through router.ts.
export const rootRoute = createRootRoute({
  // Root Suspense boundary for lazy FULL-BLEED routes (player, remote, meta/
  // guest pages — nothing chrome-bearing lives here). Shell pages (party
  // lobby, 404) are covered by AppShell's inner boundary, which keeps the
  // top bar/rail mounted while a chunk loads (MAR-049) — a root-only
  // boundary flashed the whole app dark on every lazy navigation.
  component: () => (
    <Suspense fallback={<RouteFallback />}>
      <Outlet />
    </Suspense>
  ),
  // Route render errors (16 server error): never a bare blank screen.
  errorComponent: ServerErrorPage,
});

export const authGuardRoute = createRoute({
  getParentRoute: () => rootRoute,
  id: "auth-guard",
  component: AuthGuard,
});

export const shellRoute = createRoute({
  getParentRoute: () => authGuardRoute,
  id: "shell",
  component: AppShell,
});
