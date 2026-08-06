import { createRoute } from "@tanstack/react-router";
import { ActivityPage } from "@/pages/activity/ActivityPage";
import { shellRoute } from "./layout.routes";

// Activity feed (designs area 09) — SSE-backed once the API swap lands.
export const activityRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/activity",
  component: ActivityPage,
});
