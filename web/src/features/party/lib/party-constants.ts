/** Party-mode constants; values mirror the server where the client must act on
 *  the same threshold. */

/** A follower self-corrects only beyond this drift band during playback;
 *  transitions always re-anchor immediately. */
export const PARTY_DRIFT_TOLERANCE_SECONDS = 2.5;

/** How long the scrubber holds a seek target while the server lands it; the
 *  hold covers a possible re-mint, then live tracking resumes. */
export const PARTY_SEEK_HOLD_MS = 10_000;

/** The held seek is considered landed within this band. */
export const PARTY_SEEK_LAND_BAND_SECONDS = 1;

/** How often the shell polls the visible-party list; cheap, and TanStack
 *  pauses it while the tab is unfocused. */
export const PARTY_LIST_POLL_MS = 30_000;

/** Poll cadence while a party is visible: a room can be terminated by anyone,
 *  and non-members have no other signal. */
export const PARTY_LIST_POLL_ACTIVE_MS = 5_000;

/** Detail poll while a member is parked on an already-live lobby; the SSE is
 *  deliberately not opened there because presence means watching. */
export const PARTY_LOBBY_LIVE_POLL_MS = 5_000;

/* ── Room chat & reactions ─────────────────────────────────────────────── */

/** The reaction strip must mirror the server's whitelist, which rejects any
 *  emoji not in this set. */
export const PARTY_REACTION_EMOJIS = ["❤️", "🔥", "😂", "👍", "😮", "😢", "😍", "🙏", "🎉", "😅"];

/** Client mirror of the server's chat ring depth, so an SSE burst cannot grow
 *  the cache without limit. */
export const PARTY_CHAT_CACHE_MAX = 50;

/** How long a fly-over reaction stays on screen (the removal timer). */
export const PARTY_REACTION_VISIBLE_MS = 2_800;

/** Most fly-over reactions at once; a burst beyond this drops the oldest
 *  visually (every reaction still lands as a chat line). */
export const PARTY_REACTION_MAX_VISIBLE = 4;

/** Client mirror of the server's longest-chat-body cap, so an over-long
 *  message fails fast instead of round-tripping into a 422. */
export const PARTY_CHAT_MAX_LEN = 500;

/** How long an incoming-text pill stays up before auto-dismissing; the unread
 *  dot alone is easy to miss mid-scene. */
export const PARTY_MESSAGE_TOAST_MS = 5_000;

/** Most incoming-text pills at once; beyond this the oldest is dropped
 *  because the drawer holds it and the newest matter mid-scene. */
export const PARTY_MESSAGE_TOAST_MAX = 4;

/* ── Send pacing (the client's anti-flood outbox) ──────────────────────── */

/** Minimum gap between this member's own chat POSTs, mirrored from the
 *  server's per-member floors (300 ms text, 1 s reaction, one shared clock);
 *  pacing to them keeps a burst from tripping the 429 gate. */
export const PARTY_SEND_TEXT_INTERVAL_MS = 350;
export const PARTY_SEND_REACTION_INTERVAL_MS = 1_050;

/** Retries for a send the server still throttles (clock drift, a second tab)
 *  before it surfaces as a failure, so a permanently-429 server cannot spin. */
export const PARTY_SEND_MAX_ATTEMPTS = 5;
