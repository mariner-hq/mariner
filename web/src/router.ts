import { createRootRoute, createRoute, createRouter, Outlet } from "@tanstack/react-router";
import { AuthGuard } from "@/routes/AuthGuard";
import { HomePage } from "@/routes/HomePage";
import { LoginPage } from "@/routes/LoginPage";

// Code-based route tree (no routeTree.gen.ts codegen — simpler for the
// scaffold, mechanical to migrate to file-based routing later).
const rootRoute = createRootRoute({
  component: Outlet,
});

const authGuardRoute = createRoute({
  getParentRoute: () => rootRoute,
  id: "auth-guard",
  component: AuthGuard,
});

const homeRoute = createRoute({
  getParentRoute: () => authGuardRoute,
  path: "/",
  component: HomePage,
});

const loginRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/login",
  component: LoginPage,
});

const routeTree = rootRoute.addChildren([authGuardRoute.addChildren([homeRoute]), loginRoute]);

export const router = createRouter({ routeTree });

// Typed navigation: without this declaration, useNavigate/route params accept
// any string. Registers the router instance so `to: "/login"` etc. are
// compile-checked against the actual route tree.
declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
