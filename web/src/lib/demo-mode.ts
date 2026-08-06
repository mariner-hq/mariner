/**
 * DEMO_MODE — browse every screen with no running backend.
 *
 * When true:
 *  - `useCurrentUser` resolves to a mock admin (so the shell, admin nav,
 *    and profile menu all render),
 *  - `AuthGuard` never redirects to /login,
 *  - auth pages don't auto-redirect away, and their submits just navigate
 *    home (no API call).
 *
 * Flip to `false` when the API swap lands and the app goes back to the
 * real session flow (MAR-032).
 */
export const DEMO_MODE = true;
