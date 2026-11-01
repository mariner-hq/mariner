import { createRoute } from "@tanstack/react-router";
import { shellRoute } from "./layout.routes";
import { RequestsPage } from "@/features/requests/RequestsPage";
import { parsePageParam } from "@/lib/search-serialization";
import {
  isRequestMediaTypeFilter,
  isRequestTab,
  type RequestMediaTypeFilter,
  type RequestTab,
} from "@/lib/constants";

/** The non-admin request inbox (My requests + Explore). */
export interface RequestsSearch {
  tab: RequestTab;
  /** Submitted Explore query (the draft stays local to the field). */
  q?: string;
  /** Explore type filter; absent means "all". */
  type?: RequestMediaTypeFilter;
  /** 1-based page for the active tab. */
  page?: number;
}

export const requestsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/requests",
  validateSearch: (search: Record<string, unknown>): RequestsSearch => {
    const rawQuery = typeof search.q === "string" ? search.q.trim().slice(0, 200) : "";
    return {
      tab: isRequestTab(search.tab) ? search.tab : "mine",
      q: rawQuery.length > 0 ? rawQuery : undefined,
      type: isRequestMediaTypeFilter(search.type) ? search.type : undefined,
      page: parsePageParam(search.page),
    };
  },
  component: RequestsPage,
});
