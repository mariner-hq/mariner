import { createRoute } from "@tanstack/react-router";
import { shellRoute } from "./layout.routes";
import { RequestsPage } from "@/features/requests/RequestsPage";

/** The non-admin request inbox (provider search + manual fallback). */
export const requestsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/requests",
  component: RequestsPage,
});
