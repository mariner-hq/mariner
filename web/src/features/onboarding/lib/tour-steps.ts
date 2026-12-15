import { strings } from "@/lib/strings";

export interface TourStep {
  key: keyof typeof strings.tour.steps;
  title: string;
  body: string;
}

export const TOUR_STEPS: readonly TourStep[] = [
  { key: "welcome", ...strings.tour.steps.welcome },
  { key: "browse", ...strings.tour.steps.browse },
  { key: "search", ...strings.tour.steps.search },
  { key: "room", ...strings.tour.steps.room },
  { key: "profile", ...strings.tour.steps.profile },
];
