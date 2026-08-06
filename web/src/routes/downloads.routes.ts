import { createRoute } from "@tanstack/react-router";
import { DownloadsPage } from "@/pages/downloads/DownloadsPage";
import { shellRoute } from "./layout.routes";

// Downloads & offline (designs area 14).
export const downloadsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/downloads",
  component: DownloadsPage,
});
