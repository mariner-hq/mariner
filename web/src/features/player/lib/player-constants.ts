/** How often the playing position is persisted to the server. */
export const POSITION_SAVE_INTERVAL_MS = 10_000;

/** Fatal hls.js errors get this many in-place recovery attempts before the
 *  failure overlay takes over. */
export const MAX_FATAL_RECOVERIES = 2;

/** How often the player refreshes the session while the page is open, so the
 *  server's idle watchdog never kills a paused-but-active transcode. */
export const SESSION_KEEPALIVE_MS = 30_000;

/** localStorage key for the per-browser subtitle appearance preferences. */
export const SUBTITLE_STYLE_KEY = "mariner.player.subtitle-style";

/** A seek lands directly on the media element (instead of restarting the
 *  transcode) while it stays within this much of the transcoded edge. The
 *  edge estimate (media window end) lags the real one by a couple of
 *  segments, and a small forward seek tolerates a brief wait for the next
 *  segment; anything beyond restarts the session at the target. */
export const SEEK_EDGE_SLACK_S = 30;
/**
 * The content's final stretch where an HLS session must never be anchored
 * (s). A transcode re-anchored inside the last ~30 s has too little left to
 * encode before EOF — it never emits a segment and the player stalls at
 * loading (v1 retest 2026-09-02). Targets that land here are served by the
 * existing stream instead: native-seek to the buffered edge and play out to
 * `ended`.
 */
export const FINAL_SLACK_S = 30;

/** A manual quality switch waits up to this long for the target tier's
 *  segment at the current position before switching anyway (best effort —
 *  the current quality keeps playing meanwhile). */
export const QUALITY_SWITCH_WAIT_MS = 6_000;

/** Poll interval while waiting for the target tier's playlist to cover the
 *  current position. */
export const QUALITY_SWITCH_POLL_MS = 500;

/** The target tier must have a segment at least this far past the current
 *  position (a full segment + slack) so the fragment loaded right after the
 *  switch boundary is already on disk. */
export const QUALITY_SWITCH_LOOKAHEAD_S = 8;
