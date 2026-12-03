import { isSafeRedirectPath } from "@/lib/api";

/** Explicit document navigations: the theme comes from the server's
 *  render-blocking boot payload, so a session or theme change must reload the
 *  document rather than swap a route. */

/** Unsafe targets are rejected at the sink so a dynamic caller cannot turn this
 *  helper into an open redirect. */
export function assignDocument(path: string): void {
  if (!isSafeRedirectPath(path)) return;
  window.location.assign(path);
}

/** Full reload so `/api/v1/theme/boot.js` re-resolves the caller's theme. */
export function reloadDocument(): void {
  window.location.reload();
}
