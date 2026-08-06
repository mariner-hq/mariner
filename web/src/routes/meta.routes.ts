import { createRoute } from "@tanstack/react-router";
import { DonatePage } from "@/pages/meta/DonatePage";
import { RoadmapPage } from "@/pages/meta/RoadmapPage";
import { SetupWizardPage } from "@/pages/setup/SetupWizardPage";
import { rootRoute } from "./layout.routes";

// First-run onboarding + meta pages (designs area 15).
export const setupRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/setup",
  component: SetupWizardPage,
});

export const donateRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/donate",
  component: DonatePage,
});

export const roadmapRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/roadmap",
  component: RoadmapPage,
});
