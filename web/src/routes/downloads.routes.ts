import { createElement } from "react";
import { listPageSearch } from "@/lib/list-page";
import { createRoute } from "@tanstack/react-router";
import { DownloadsPage } from "@/pages/downloads/DownloadsPage";
import { shellRoute } from "./layout.routes";

// Downloads & offline.
export const downloadsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/downloads",
  validateSearch: listPageSearch,
  component: function DownloadsPageRoute() {
    const { page } = downloadsRoute.useSearch();
    return createElement(DownloadsPage, { page });
  },
});
