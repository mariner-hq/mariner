import { createElement } from "react";
import { listPageSearch } from "@/lib/list-page";
import { createRoute } from "@tanstack/react-router";
import { ActivityPage } from "@/pages/activity/ActivityPage";
import { shellRoute } from "./layout.routes";

export const activityRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/activity",
  validateSearch: listPageSearch,
  component: function ActivityPageRoute() {
    const { page } = activityRoute.useSearch();
    return createElement(ActivityPage, { page });
  },
});
