import { createRoute } from "@tanstack/react-router";
import { PartyPage } from "@/pages/party/PartyPage";
import { RemotePage } from "@/pages/party/RemotePage";
import { authGuardRoute, shellRoute } from "./layout.routes";

// Watch-together & remote control (designs area 17).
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
