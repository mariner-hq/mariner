import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { authGuardRoute, shellRoute } from "./layout.routes";

// Watch-together & remote control (designs area 17). Rarely visited —
// lazy-loaded (ADR-033 §8).
const PartyPage = lazyPage(() => import("@/pages/party/PartyPage").then((m) => ({ default: m.PartyPage })));
const RemotePage = lazyPage(() => import("@/pages/party/RemotePage").then((m) => ({ default: m.RemotePage })));

export const partyRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/party",
  component: PartyPage,
});

// Full-bleed gesture remote — outside the shell, guarded like everything else.
export const remoteRoute = createRoute({
  getParentRoute: () => authGuardRoute,
  path: "/remote",
  component: RemotePage,
});
