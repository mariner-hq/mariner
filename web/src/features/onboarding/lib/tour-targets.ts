/**
 * The DOM anchor ids the guided tour points at. Components opt in by adding a
 * matching `data-tour="<id>"` attribute, so the tour never reaches into another
 * component's internals to find an element.
 */
export const TOUR_TARGETS = {
  featured: "featured",
  continueWatching: "continue-watching",
  search: "search",
  nav: "nav",
  profile: "profile",
} as const;

export type TourTarget = (typeof TOUR_TARGETS)[keyof typeof TOUR_TARGETS];

/** CSS selector for a tour target's anchor element(s). */
export function tourTargetSelector(target: TourTarget): string {
  return `[data-tour="${target}"]`;
}

/** Visible anchor for a target. A target can render more than one element
 *  (the desktop rail and the mobile bottom nav share `nav`); the first one
 *  actually laid out wins, which keeps the tour responsive. */
export function findVisibleTourTarget(target: TourTarget): HTMLElement | null {
  const candidates = document.querySelectorAll<HTMLElement>(tourTargetSelector(target));
  return Array.from(candidates).find((element) => element.getClientRects().length > 0) ?? null;
}
