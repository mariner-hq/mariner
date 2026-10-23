-- Server-wide share scope (MAR-093). One-button "share my server" issues a
-- single token that grants every library, instead of issuing one token per
-- library.
--
-- SQLite cannot ALTER a CHECK constraint, so `share_tokens` is rebuilt. This
-- is the pre-alpha in-place migration window (founding premise; MAR-131
-- consolidates history before 0.1.0).
--
-- The library/item arms are unchanged; the new 'server' arm carries neither
-- scope id (the schema CHECK keeps the three shapes mutually exclusive).

CREATE TABLE share_tokens_new (
    token       TEXT PRIMARY KEY NOT NULL,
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

INSERT INTO share_tokens_new
    (token, scope_type, library_id, item_id, created_by, created_at, expires_at, revoked_at)
    SELECT token, scope_type, library_id, item_id, created_by, created_at, expires_at, revoked_at
    FROM share_tokens;

DROP TABLE share_tokens;
ALTER TABLE share_tokens_new RENAME TO share_tokens;

CREATE INDEX idx_share_tokens_created_by ON share_tokens(created_by);
