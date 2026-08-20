import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { authGuardRoute } from "./layout.routes";

// Video player (designs area 07) — full-bleed, outside the app shell.
// Lazy-loaded (ADR-033 §8): the player is a big, rarely-opened chunk.
const PlayerPage = lazyPage(() => import("@/features/player/PlayerPage").then((m) => ({ default: m.PlayerPage })));

export const playerRoute = createRoute({
  getParentRoute: () => authGuardRoute,
  path: "/player/$id",
  component: PlayerPage,
});
