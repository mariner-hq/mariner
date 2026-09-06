import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { authGuardRoute, shellRoute } from "./layout.routes";

// Watch-together lobby (designs area 17 / MAR-049): the ready room for one
// item. Lazy-loaded (ADR-033 §8) — rarely visited, like the player.
const PartyLobbyPage = lazyPage(() =>
  import("@/features/party/PartyLobbyPage").then((m) => ({ default: m.PartyLobbyPage })),
);
const RemotePage = lazyPage(() => import("@/pages/party/RemotePage").then((m) => ({ default: m.RemotePage })));

export const partyRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/party/$id",
  component: PartyLobbyPage,
});

// Full-bleed gesture remote — outside the shell, guarded like everything else.
export const remoteRoute = createRoute({
  getParentRoute: () => authGuardRoute,
  path: "/remote",
  component: RemotePage,
});
