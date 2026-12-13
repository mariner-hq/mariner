-- Mariner 0.1.0 schema, entity `identity`.
--
-- Accounts and their session surface: users, registered devices, bearer
-- sessions, the per-user profile (with parental-control rating and theme),
-- profile preferences, and the user-to-library visibility grants.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * users
--   * devices
--   * sessions
--   * profiles
--   * profile_preferences
--   * user_libraries
--   * idx_users_oidc_identity
--   * idx_devices_user_id
--   * idx_devices_last_seen
--   * idx_sessions_user_id
--   * idx_sessions_expires_at
--   * idx_sessions_device_id
--   * idx_user_libraries_library
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE users (
    id              TEXT PRIMARY KEY,
    username        TEXT NOT NULL UNIQUE,
    password_hash   TEXT NOT NULL,
    display_name    TEXT,
    is_admin        INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    oidc_subject    TEXT,
    oidc_issuer     TEXT,
    pin_hash        TEXT,
    pin_failed_attempts INTEGER NOT NULL DEFAULT 0,
    pin_locked_until INTEGER
);

CREATE TABLE devices (
    id             TEXT PRIMARY KEY NOT NULL,
    user_id        TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token          TEXT NOT NULL,
    kind           TEXT NOT NULL DEFAULT 'web',
    label          TEXT,
    name           TEXT,
    platform       TEXT,
    browser        TEXT,
    model          TEXT,
    first_seen_at  INTEGER NOT NULL,
    last_seen_at   INTEGER NOT NULL,
    merged_into_id TEXT REFERENCES devices(id) ON DELETE SET NULL,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL,
    UNIQUE(user_id, token)
);

CREATE TABLE sessions (
    id          TEXT PRIMARY KEY NOT NULL,     -- opaque revocation id
    token       TEXT NOT NULL UNIQUE,          -- the bearer credential (unchanged hot path)
    user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    pin_override_expires_at INTEGER,
    device_id   TEXT REFERENCES devices(id) ON DELETE SET NULL,
    last_seen_at INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE profiles (
    id                  TEXT PRIMARY KEY NOT NULL,
    user_id             TEXT NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    display_name        TEXT NOT NULL,
    kind                TEXT NOT NULL DEFAULT 'standard'
                            CHECK(kind IN ('standard', 'kid', 'grandparent')),
    avatar_key          TEXT,
    max_content_rating  TEXT,
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL,
    theme_id            TEXT
);

CREATE TABLE profile_preferences (
    profile_id  TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    key         TEXT NOT NULL,
    value       TEXT NOT NULL,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (profile_id, key)
);

CREATE TABLE user_libraries (
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    library_id TEXT NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, library_id)
);

CREATE UNIQUE INDEX idx_users_oidc_identity
    ON users(oidc_issuer, oidc_subject)
    WHERE oidc_subject IS NOT NULL;

CREATE INDEX idx_devices_user_id ON devices(user_id);

CREATE INDEX idx_devices_last_seen ON devices(user_id, last_seen_at DESC);

CREATE INDEX idx_sessions_user_id ON sessions(user_id);

CREATE INDEX idx_sessions_expires_at ON sessions(expires_at);

CREATE INDEX idx_sessions_device_id ON sessions(device_id);

CREATE INDEX idx_user_libraries_library ON user_libraries(library_id);
