import { Suspense } from "react";
import { createRootRoute, createRoute, Outlet } from "@tanstack/react-router";
import { RouteFallback } from "@/components/ui/RouteFallback";
import { AuthGuard } from "@/pages/auth/AuthGuard";
import { ServerErrorPage } from "@/pages/errors/ServerErrorPage";
import { AppShell } from "@/components/shell/AppShell";
import { listingContext } from "@/hooks/use-listing-visit";

// Structural parents for every user-flow route module (routes/*.routes.ts):
// root → auth-guard → shell. Kept here so flow files import the parents without a circular import through router.ts.
export const rootRoute = createRootRoute({
  beforeLoad: listingContext,
  // Root Suspense boundary for lazy FULL-BLEED routes (player, remote, meta/guest pages). Shell pages
  // rely on AppShell's inner boundary instead, which keeps the top bar/rail mounted while a chunk
  // loads — a root-only boundary flashed the whole app dark on every lazy navigation.
  component: () => (
    <Suspense fallback={<RouteFallback />}>
      <Outlet />
    </Suspense>
  ),
  // Route render errors never land on a bare blank screen.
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
