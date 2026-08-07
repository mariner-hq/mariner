import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { rootRoute } from "./layout.routes";

// Token-scoped guest access (MAR-036, designs area 13) — public, no session.
// Rarely visited — lazy-loaded (ADR-033 §8).
const GuestSharePage = lazyPage(() => import("@/pages/guest/GuestSharePage").then((m) => ({ default: m.GuestSharePage })));
const GuestRequestPage = lazyPage(() => import("@/pages/guest/GuestRequestPage").then((m) => ({ default: m.GuestRequestPage })));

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
