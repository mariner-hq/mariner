import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { rootRoute } from "./layout.routes";

// First-run onboarding + meta pages (designs area 15). Rarely visited —
// lazy-loaded (ADR-033 §8) so they stay out of the eager bundle.
const SetupWizardPage = lazyPage(() => import("@/pages/setup/SetupWizardPage").then((m) => ({ default: m.SetupWizardPage })));
const DonatePage = lazyPage(() => import("@/pages/meta/DonatePage").then((m) => ({ default: m.DonatePage })));
const RoadmapPage = lazyPage(() => import("@/pages/meta/RoadmapPage").then((m) => ({ default: m.RoadmapPage })));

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
