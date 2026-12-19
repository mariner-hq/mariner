-- Hash opaque bearer credentials at rest.
--
-- Existing raw session, device and guest-share tokens are intentionally
-- invalidated (the owner accepted the one-time breaking upgrade): no plaintext
-- credential may survive in the database. New rows store only the deterministic
-- `sha256:<hex>` TokenHash in the existing `token` columns.
--
-- share_tokens is rebuilt to add an opaque management id; the raw token is now
-- returned only once at creation and addressed by id for revoke/purge.

DELETE FROM sessions;

UPDATE devices SET merged_into_id = NULL;
DELETE FROM devices;

DROP TABLE share_tokens;

CREATE TABLE share_tokens (
    id          TEXT PRIMARY KEY NOT NULL,
    token       TEXT NOT NULL UNIQUE,
    scope_type  TEXT NOT NULL CHECK (scope_type IN ('library', 'item', 'server')),
    library_id  TEXT REFERENCES libraries(id) ON DELETE RESTRICT,
    item_id     TEXT REFERENCES media_items(id) ON DELETE RESTRICT,
    created_by  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER,
    revoked_at  INTEGER,
    CHECK (
        (scope_type = 'library' AND library_id IS NOT NULL AND item_id IS NULL) OR
        (scope_type = 'item' AND item_id IS NOT NULL AND library_id IS NULL) OR
        (scope_type = 'server' AND library_id IS NULL AND item_id IS NULL)
    )
);

CREATE INDEX idx_share_tokens_created_by ON share_tokens(created_by);
