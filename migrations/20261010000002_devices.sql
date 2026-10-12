-- Client device identity (MAR-096). A device groups one browser installation
-- (or, later, a native app) across its logins so the device list shows one
-- entry per device, not one per session. The device token is server-issued and
-- opaque; it is NOT an auth credential (the session token still authenticates).
-- No backfill: pre-alpha, existing dev databases are recreated.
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

CREATE INDEX idx_devices_user_id ON devices(user_id);
CREATE INDEX idx_devices_last_seen ON devices(user_id, last_seen_at DESC);

ALTER TABLE sessions ADD COLUMN device_id TEXT REFERENCES devices(id) ON DELETE SET NULL;
ALTER TABLE sessions ADD COLUMN last_seen_at INTEGER NOT NULL DEFAULT 0;

CREATE INDEX idx_sessions_device_id ON sessions(device_id);
