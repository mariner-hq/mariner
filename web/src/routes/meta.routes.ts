import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { rootRoute } from "./layout.routes";

// First-run onboarding + meta pages — rarely visited, so lazy-loaded out of the eager bundle.
const SetupWizardPage = lazyPage(() => import("@/pages/setup/SetupWizardPage").then((m) => ({ default: m.SetupWizardPage })));
const DonatePage = lazyPage(() => import("@/pages/meta/DonatePage").then((m) => ({ default: m.DonatePage })));
const RoadmapPage = lazyPage(() => import("@/pages/meta/RoadmapPage").then((m) => ({ default: m.RoadmapPage })));
const AboutPage = lazyPage(() => import("@/pages/meta/AboutPage").then((m) => ({ default: m.AboutPage })));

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

// Public so a guest viewing a share can reach the provider notices too.
export const aboutRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/about",
  component: AboutPage,
});
