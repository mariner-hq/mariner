import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { authGuardRoute } from "./layout.routes";

// Video player (designs area 07) — full-bleed, outside the app shell.
// Lazy-loaded (ADR-033 §8): the player is a big, rarely-opened chunk.
const PlayerPage = lazyPage(() => import("@/features/player/PlayerPage").then((m) => ({ default: m.PlayerPage })));

/** Player search params. `party` = watch-together mode (MAR-049): the player
 *  attaches to the party's shared HLS session instead of minting its own. */
export interface PlayerSearch {
  party?: string;
}

export const playerRoute = createRoute({
  getParentRoute: () => authGuardRoute,
  path: "/player/$id",
  validateSearch: (search: Record<string, unknown>): PlayerSearch => ({
    party: typeof search.party === "string" && search.party.length > 0 ? search.party : undefined,
  }),
  component: PlayerPage,
});
