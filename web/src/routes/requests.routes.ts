import { createRoute } from "@tanstack/react-router";
import { shellRoute } from "./layout.routes";
import { RequestsPage } from "@/features/requests/RequestsPage";
import { isRequestTab, type RequestTab } from "@/lib/constants";

/** The non-admin request inbox (My requests + Explore). */
export const requestsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/requests",
  validateSearch: (search: Record<string, unknown>): { tab: RequestTab } => ({
    tab: isRequestTab(search.tab) ? search.tab : "mine",
  }),
  component: RequestsPage,
});
