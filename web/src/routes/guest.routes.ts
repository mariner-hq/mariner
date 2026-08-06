import { createRoute } from "@tanstack/react-router";
import { GuestRequestPage } from "@/pages/guest/GuestRequestPage";
import { GuestSharePage } from "@/pages/guest/GuestSharePage";
import { rootRoute } from "./layout.routes";

// Token-scoped guest access (MAR-036, designs area 13) — public, no session.
export const guestShareRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/share/$token",
  component: GuestSharePage,
});

export const guestRequestRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/share/$token/request",
  component: GuestRequestPage,
});
