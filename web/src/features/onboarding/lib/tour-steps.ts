import type { Placement } from "@floating-ui/react";
import { strings } from "@/lib/strings";
import { TOUR_TARGETS, type TourTarget } from "./tour-targets";

/** One stop on the guided tour: the element to spotlight and the copy shown
 *  in its callout. Order is the presentation order. */
export interface TourStep {
  target: TourTarget;
  title: string;
  body: string;
  placement: Placement;
}

export const TOUR_STEPS: readonly TourStep[] = [
  {
    target: TOUR_TARGETS.featured,
    ...strings.tour.steps.featured,
    placement: "bottom",
  },
  {
    target: TOUR_TARGETS.continueWatching,
    ...strings.tour.steps.continueWatching,
    placement: "top",
  },
  {
    target: TOUR_TARGETS.search,
    ...strings.tour.steps.search,
    placement: "bottom",
  },
  {
    target: TOUR_TARGETS.nav,
    ...strings.tour.steps.nav,
    placement: "right",
  },
  {
    target: TOUR_TARGETS.profile,
    ...strings.tour.steps.profile,
    placement: "bottom-end",
  },
];
