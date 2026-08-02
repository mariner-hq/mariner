-- MAR-034 parental controls.
--
-- Two additive columns on users:
--   * max_content_rating TEXT  — admin-set maximum allowed content rating for
--     this account (a known rating string such as "PG-13" or "TV-14"; NULL =
--     unrestricted). The value is validated against the curated rating table
--     in crates/core/src/parental.rs at write time (the admin API rejects
--     unknown strings).
--   * pin_hash TEXT            — Argon2id PHC hash of the short numeric PIN
--     that temporarily lifts the restriction for a session (NULL = no PIN
--     configured). Separate from the account password (MAR-034 design
--     decision: the PIN is for "parent lets the kid watch one specific thing").
--
-- One additive column on sessions:
--   * pin_override_expires_at  — Unix epoch seconds. When set, the user's
--     content restriction is lifted for this session until this time. Set to
--     the session's own expires_at on successful PIN verification, so the
--     override never outlives the session ("remainder of the current session
--     only" — MAR-034 design decision).

ALTER TABLE users ADD COLUMN max_content_rating TEXT;
ALTER TABLE users ADD COLUMN pin_hash TEXT;

-- PIN brute-force protection (production-hardening): failed override
-- attempts are counted per user; after the service's MAX_PIN_ATTEMPTS the
-- PIN is locked until pin_locked_until (unix seconds, NULL = not locked).
-- The lock is per-account, not per-session, so re-login cannot reset it.
ALTER TABLE users ADD COLUMN pin_failed_attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN pin_locked_until INTEGER;

ALTER TABLE sessions ADD COLUMN pin_override_expires_at INTEGER;
