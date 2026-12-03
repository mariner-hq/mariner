import { createRoute } from "@tanstack/react-router";
import { ActivityPage } from "@/pages/activity/ActivityPage";
import { shellRoute } from "./layout.routes";

export const activityRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/activity",
  component: ActivityPage,
});
