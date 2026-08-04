-- MAR-046: Offline downloads / mobile sync
--
-- Tracks per-device download records with cached transcoded files.
-- Files are cached under `downloads.cache_dir` and cleaned up when the
-- `downloads.ttl_seconds` expires, mirroring MAR-031's segment-TTL pattern.
--
-- Design decisions:
--   - CASCADE on both FKs — a download record has no independent identity
--     worth preserving when the user or item is gone (same deliberate exception
--     to ADR-011 as favorites/playback_state).
--   - No UNIQUE constraint — a user may re-download the same item to the same
--     device after expiry, producing a new row with a new cached file.
--   - `device_id` is a client-supplied opaque string (e.g. mobile app UUID).
--     The server does not interpret it.
--   - `file_size` is stored so the device-management screen and clients can
--     report download size without stat-ing the file.
--   - Timestamps are Unix epoch seconds (INTEGER), same as every other table.

CREATE TABLE IF NOT EXISTS downloads (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_item_id INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    device_id   TEXT    NOT NULL,
    file_path   TEXT    NOT NULL,
    file_size   INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL
);

-- Reverse lookups for device-management queries ("downloads on this device").
CREATE INDEX IF NOT EXISTS idx_downloads_user_device
    ON downloads(user_id, device_id);

-- Reverse lookup for media-item-level queries (e.g. "is this item downloaded?").
CREATE INDEX IF NOT EXISTS idx_downloads_media_item
    ON downloads(media_item_id);

-- Expiry scan for background cleanup (`WHERE expires_at <= ?`).
CREATE INDEX IF NOT EXISTS idx_downloads_expires_at
    ON downloads(expires_at);
