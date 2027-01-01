import { createRoute } from "@tanstack/react-router";
import { PlayerPage } from "@/features/player/PlayerPage";
import { authGuardRoute } from "./layout.routes";

// Video player — full-bleed, outside the app shell.
// Mount the route coordinator without a Suspense transition. The playback
// engine still imports hls.js only when the selected source needs it.

/** Player search params. `party` = watch-together mode: the player attaches to
 *  the party's shared HLS session instead of minting its own. */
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
