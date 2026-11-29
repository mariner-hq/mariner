import { isSafeRedirectPath } from "@/lib/api";

/** Explicit document navigations.
 *
 *  The theme is resolved by the server's render-blocking boot payload, so a
 *  change to the session or the active theme must reload the document rather
 *  than swap a route in the SPA. Routing owns this side effect; components and
 *  data hooks call these helpers instead of touching `window.location`. */

/** Full load to `path`. Unsafe targets (scheme-relative, absolute origins,
 *  non-root paths) are rejected at the sink so a future dynamic caller cannot
 *  turn this helper into an open redirect. */
export function assignDocument(path: string): void {
  if (!isSafeRedirectPath(path)) return;
  window.location.assign(path);
}

/** Full reload so `/api/v1/theme/boot.js` re-resolves the caller's theme. */
export function reloadDocument(): void {
  window.location.reload();
}
