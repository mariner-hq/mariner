import { strings } from "@/lib/strings";
import type { TourIllustrationVariant } from "../components/TourIllustration";

/** One stop on the guided tour: a mock-UI illustration plus its copy. Order is
 *  the presentation order. The tour is self-contained — steps reference a mock
 *  illustration variant, not a live DOM element. */
export interface TourStep {
  key: TourIllustrationVariant;
  title: string;
  body: string;
}

export const TOUR_STEPS: readonly TourStep[] = [
  { key: "welcome", ...strings.tour.steps.welcome },
  { key: "browse", ...strings.tour.steps.browse },
  { key: "search", ...strings.tour.steps.search },
  { key: "navigate", ...strings.tour.steps.navigate },
  { key: "profile", ...strings.tour.steps.profile },
];
