import { Suspense } from "react";
import { createRootRoute, createRoute, Outlet } from "@tanstack/react-router";
import { RouteFallback } from "@/components/ui/route-fallback";
import { AuthGuard } from "@/pages/auth/AuthGuard";
import { ServerErrorPage } from "@/pages/errors/ServerErrorPage";
import { AppShell } from "@/components/shell/app-shell";

// Structural parents for every user-flow route module (routes/*.routes.ts):
// root → auth-guard → shell. Kept in their own module so flow files can
// import the parents without a circular import through router.ts.
export const rootRoute = createRootRoute({
  // Suspense boundary for lazy route chunks (ADR-033 §8 — player + admin
  // are code-split; every other route resolves synchronously).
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
