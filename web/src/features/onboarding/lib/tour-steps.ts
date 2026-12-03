import { strings } from "@/lib/strings";
import type { TourIllustrationVariant } from "../components/TourIllustration";

/** One stop on the guided tour: a mock-illustration variant plus its copy, in
 *  presentation order. The tour is self-contained — it never targets live DOM. */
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
