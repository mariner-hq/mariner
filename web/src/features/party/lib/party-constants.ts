/** Party-mode constants (MAR-049). Values mirror the server's party module
 *  where the client must act on the same threshold (drift tolerance). */

/** A follower self-corrects to the server anchor only when the local position
 *  drifts beyond this band during continuous playback (design note §6:
 *  2–3 s). Transitions (pause/seek/resume) always re-anchor immediately. */
export const PARTY_DRIFT_TOLERANCE_SECONDS = 2.5;

/** How long the party-mode scrubber holds the click target after a seek while
 *  the server lands it (MAR-049). A far seek re-mints server-side and its
 *  transport arrives only once the new window's first segment exists — the
 *  hold covers that window plus slot-wait/retry bounds; when it expires the
 *  scrubber resumes live tracking (the seek was declined, failed, or
 *  superseded by another member's last-writer-wins seek). */
export const PARTY_SEEK_HOLD_MS = 10_000;

/** The element counts as having landed at the held seek target within this
 *  band — the hold ends and live tracking resumes. */
export const PARTY_SEEK_LAND_BAND_SECONDS = 1;

/** How often the shell polls the visible-party list while mounted. Cheap:
 *  in-memory rooms, and TanStack pauses the interval while the tab is
 *  unfocused. */
export const PARTY_LIST_POLL_MS = 30_000;

/** Poll cadence while at least one party IS visible (MAR-049): a room can be
 *  terminated by anyone (last member leaves, item completes) and non-members
 *  have no event channel — the poll is their only signal. 30 s of stale
 *  "party is going" after a termination is too long when the indicator is
 *  actually showing something. */
export const PARTY_LIST_POLL_ACTIVE_MS = 5_000;

/** Detail poll while a MEMBER is parked on an already-LIVE room's lobby
 *  (MAR-049): the live lobby no longer opens the room SSE (a seat is armed
 *  only while its player is open — presence means watching), so the parked
 *  page learns seat changes, its own seat's grace eviction, and the room's
 *  teardown through a light detail poll instead. */
export const PARTY_LOBBY_LIVE_POLL_MS = 5_000;

/* ── Room chat & reactions ─────────────────────────────────────────────── */

/** The reaction emoji strip — the client preset. MUST mirror the server's
 *  whitelist (`PARTY_CHAT_REACTION_EMOJIS` in `crates/core/.../party.rs`):
 *  the server rejects anything not in its set, so drift here shows up as a
 *  rejected send, not a display bug. */
export const PARTY_REACTION_EMOJIS = ["❤️", "🔥", "😂", "👍", "😮", "😢", "😍", "🙏", "🎉", "😅"];

/** Client-side mirror of the server's chat ring depth — the cache is bounded
 *  so an SSE burst can never grow it without limit (the server ring and the
 *  reconnect backfill agree on the same depth). */
export const PARTY_CHAT_CACHE_MAX = 50;

/** How long a fly-over reaction stays on screen (the removal timer). */
export const PARTY_REACTION_VISIBLE_MS = 2_800;

/** Most fly-over reactions shown at once — a burst beyond this drops the
 *  oldest visually (every reaction still lands as a chat line). */
export const PARTY_REACTION_MAX_VISIBLE = 4;

/** Client-side mirror of the server's longest-chat-body cap
 *  (`PARTY_CHAT_MAX_LEN` in `crates/core/.../party.rs`) — the chat input's
 *  `maxLength`, so an over-long message fails fast client-side instead of
 *  round-tripping into a generic 422. */
export const PARTY_CHAT_MAX_LEN = 500;

/** How long an incoming-text chat pill stays up before auto-dismissing
 *  (v1 feedback: the unread dot alone is easy to miss mid-scene). */
export const PARTY_MESSAGE_TOAST_MS = 5_000;

/** Most incoming-text pills shown at once — beyond this the OLDEST toasts
 *  are dropped (they are readable in the drawer; the newest arrivals are
 *  what matter mid-scene). */
export const PARTY_MESSAGE_TOAST_MAX = 4;

/* ── Send pacing (the client's anti-flood outbox) ──────────────────────── */

/** Minimum gap between this member's own chat POSTs, mirrored from the
 *  server's per-member floors (`PARTY_CHAT_TEXT_COOLDOWN` /
 *  `PARTY_CHAT_REACTION_COOLDOWN` in `crates/core/.../party.rs`: 300 ms for
 *  a text, 1 s for a reaction, on ONE shared clock). The client paces to
 *  these floors (+ a small latency slack) so a burst enqueues instead of
 *  tripping the server's 429 gate — the floor stays as the enforcement
 *  backstop for misbehaving clients. The wait is anchored on OUR receipt of
 *  the server's 204 (which post-dates the server's own stamp), so the floor
 *  can never be undercut by network latency. */
export const PARTY_SEND_TEXT_INTERVAL_MS = 350;
export const PARTY_SEND_REACTION_INTERVAL_MS = 1_050;

/** How many times the outbox retries a send the server still throttles
 *  (clock drift / a second tab of the same user) before surfacing it as a
 *  failure — a permanently-429 server must not spin forever. */
export const PARTY_SEND_MAX_ATTEMPTS = 5;
