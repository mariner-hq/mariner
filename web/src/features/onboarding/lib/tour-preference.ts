/**
 * The hidden profile preference that records whether the first-run tour has
 * been seen. It is account-scoped (ADR-072: one profile per account) and
 * hidden from the settings UI — the registry flags it `hidden` server-side.
 */
export const TOUR_COMPLETION_KEY = "onboarding.tour_completed";
