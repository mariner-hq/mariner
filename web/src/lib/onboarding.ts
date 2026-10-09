/**
 * Shared onboarding state keys. Lives in `lib/` (not inside a feature folder)
 * so both the onboarding and profile features can consume it without a
 * cross-feature dependency.
 *
 * The value is the hidden profile preference that records whether the
 * first-run tour has been seen. It is account-scoped and hidden from the
 * settings UI — the preference registry flags it `hidden` server-side.
 */
export const TOUR_COMPLETION_KEY = "onboarding.tour_completed";
