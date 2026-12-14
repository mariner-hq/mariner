/** The hidden, account-scoped profile preference recording whether the
 *  first-run tour was seen; the server flags it `hidden` from settings. */
export const TOUR_COMPLETION_KEY = "onboarding.tour_completed";

/** Hidden account-scoped marker written when the first-run setup wizard exits.
 *  Once set, the wizard route redirects to the admin dashboard and never reopens. */
export const SETUP_COMPLETION_KEY = "onboarding.setup_completed";
