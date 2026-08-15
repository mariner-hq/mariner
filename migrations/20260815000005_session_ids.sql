-- Sessions gain an opaque `id` so the admin device list can revoke sessions
-- without exposing the raw bearer token (the token stays the PK and the
-- hot token-lookup path is unchanged). Existing rows get random UUID-shaped
-- ids; new rows are minted application-side as UUID v7 (ADR-030).
--
-- The table is rebuilt because SQLite cannot backfill a NOT NULL column
-- with generated UUIDs via ALTER TABLE. Nothing references `sessions`, so
-- the rename is safe; the user_id FK and the expiry index are recreated.
PRAGMA foreign_keys = OFF;

ALTER TABLE sessions RENAME TO sessions_legacy;

CREATE TABLE sessions (
    id          TEXT PRIMARY KEY NOT NULL,     -- opaque revocation id
    token       TEXT NOT NULL UNIQUE,          -- the bearer credential (unchanged hot path)
    user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    pin_override_expires_at INTEGER
);

INSERT INTO sessions (id, token, user_id, created_at, expires_at, pin_override_expires_at)
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-' ||
       lower(hex(randomblob(2))) || '-' || lower(hex(randomblob(2))) || '-' ||
       lower(hex(randomblob(6))),
       token, user_id, created_at, expires_at, pin_override_expires_at
FROM sessions_legacy;

DROP TABLE sessions_legacy;

CREATE INDEX idx_sessions_user_id ON sessions(user_id);
CREATE INDEX idx_sessions_expires_at ON sessions(expires_at);

PRAGMA foreign_keys = ON;
