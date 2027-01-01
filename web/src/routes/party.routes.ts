import { createRoute, redirect } from "@tanstack/react-router";
import { surfaces } from "@/lib/surfaces";
import { lazyPage } from "@/lib/lazy";
import { authGuardRoute, shellRoute } from "./layout.routes";

// Watch-together lobby: the ready room for one item; lazy-loaded like the player.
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
  beforeLoad: () => {
    if (!surfaces.remote) throw redirect({ to: "/", replace: true });
  },
  component: RemotePage,
});
