import { createRoute } from "@tanstack/react-router";
import { isSafeRedirectPath } from "@/lib/api";
import { LoginPage } from "@/pages/auth/LoginPage";
import { RegisterPage } from "@/pages/auth/RegisterPage";
import { rootRoute } from "./layout.routes";

/** /login search params: why the user landed here (session expiry, P1.5) and
 *  where to send them after signing in. `redirect` is restricted to same-
 *  origin paths before it can reach the page or window.location. */
export type LoginSearch = { reason?: "expired"; redirect?: string };

// Sign-in flow (designs area 01: auth & first run).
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

// First-run admin registration — closes once the first admin exists (MAR-032).
export const registerRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/register",
  component: RegisterPage,
});
