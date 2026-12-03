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
 * The minimum content a freshly anchored HLS session must have left after
 * its start point (s). A session re-anchored at the very end used to stall
 * at loading (v1 retest 2026-09-02); the root cause turned out to be the
 * server's startup-failure fallback killing fast SUCCESSFUL tail encodes —
 * fixed server-side. Near-end re-anchor targets are still capped to leave
 * ≥ this much content so a skip/scrub to the last seconds lands at
 * `end − HLS_END_RUNWAY_S` (end − 1 s) and the tail plays out to `ended`.
 */
export const HLS_END_RUNWAY_S = 1;

/** How long the playback-mode decision waits for the probe before falling
 *  back to HLS. A null summary means the probe is still running (or the file
 *  is unprobeable); waiting forever leaves the player spinning, so transcode
 *  after this grace and refetch the probe for the next decision. Long enough
 *  for a slow disk, short enough that a stuck probe never looks hung. */
export const PROBE_DECISION_GRACE_MS = 6_000;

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
