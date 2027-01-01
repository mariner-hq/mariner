import { useRouteContext, type ParsedLocation } from "@tanstack/react-router";

declare module "@tanstack/react-router" {
  interface HistoryState {
    listingVisit?: string;
  }
}

/** Resolve the visit with the route match. Reading the pending location in
 * the old page would pair the next visit with the previous search params. */
export function listingContext({ location }: { location: ParsedLocation }) {
  return { listingVisit: location.state.listingVisit ?? location.state.__TSR_key };
}

/** Back/Forward restores the entry's own page series. A new search or sort
 * gets a new entry; view-only changes explicitly carry the old visit over. */
export function useListingVisit() {
  return useRouteContext({ strict: false, select: (context) => context.listingVisit });
}

export function listingNavigation(visit: string | undefined, change: { view?: string }) {
  return change.view ? { listingVisit: visit } : {};
}
