import { createRoute } from "@tanstack/react-router";
import { isSafeRedirectPath } from "@/lib/api";
import { LoginPage } from "@/pages/auth/LoginPage";
import { RegisterPage } from "@/pages/auth/RegisterPage";
import { ConnectPage } from "@/pages/auth/ConnectPage";
import { authGuardRoute, rootRoute } from "./layout.routes";

export const connectRoute = createRoute({
  getParentRoute: () => authGuardRoute,
  path: "/connect",
  component: ConnectPage,
});

/** /login search params: why the user landed here and where to send them after
 *  signing in. `redirect` is restricted to same-origin paths before it reaches the page. */
export type LoginSearch = { reason?: "expired"; redirect?: string };

export const loginRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/login",
  validateSearch: (search: Record<string, unknown>): LoginSearch => ({
    reason: search.reason === "expired" ? "expired" : undefined,
    redirect:
      typeof search.redirect === "string" && isSafeRedirectPath(search.redirect)
        ? search.redirect
        : undefined,
  }),
  component: LoginPage,
});

// First-run admin registration — closes once the first admin exists.
export const registerRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/register",
  component: RegisterPage,
});
