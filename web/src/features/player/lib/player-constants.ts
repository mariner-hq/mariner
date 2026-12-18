/** How often the playing position is persisted to the server. */
export const POSITION_SAVE_INTERVAL_MS = 10_000;

/** Fatal hls.js errors get this many in-place recoveries before the overlay. */
export const MAX_FATAL_RECOVERIES = 2;

/** Consecutive fragment-404 re-mints allowed without a buffered fragment before
 *  surfacing the error. A buffered fragment resets the counter. */
export const MAX_FRAGMENT_REMINT_ATTEMPTS = 2;

/** How often the player refreshes the session so the idle watchdog never kills
 *  a paused-but-active transcode. */
export const SESSION_KEEPALIVE_MS = 30_000;

export const SUBTITLE_STYLE_KEY = "mariner.player.subtitle-style";

/** A seek lands on the media element (not a new session) while within this much
 *  of the transcoded edge; the estimate lags a couple of segments. Beyond it,
 *  the session restarts at the target. */
export const SEEK_EDGE_SLACK_S = 30;
/** The minimum content a freshly anchored HLS session must leave after its start
 *  (s), so a scrub to the last seconds lands at `end − 1 s` and plays to `ended`. */
export const HLS_END_RUNWAY_S = 1;

/** A manual quality switch waits this long for the target tier's segment at the
 *  current position before switching anyway. */
export const QUALITY_SWITCH_WAIT_MS = 6_000;

/** Poll interval while waiting for that segment to be available. */
export const QUALITY_SWITCH_POLL_MS = 500;

/** The target tier needs a segment this far past the current position so the
 *  first fragment after the switch boundary is already on disk. */
export const QUALITY_SWITCH_LOOKAHEAD_S = 8;
