-- Session store for MAR-032 (auth). One row per active login session.
-- Tokens are UUID v4 strings — the caller (UserService) generates them
-- rather than relying on database-side randomness. user_id is a UUID v7
-- string referencing users(id).
-- expires_at: Unix epoch seconds. The auth middleware rejects sessions
-- past this timestamp. Background cleanup deletes them.

CREATE TABLE IF NOT EXISTS sessions (
    token       TEXT PRIMARY KEY NOT NULL,
    user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL
);

CREATE INDEX idx_sessions_user_id ON sessions(user_id);
CREATE INDEX idx_sessions_expires_at ON sessions(expires_at);
