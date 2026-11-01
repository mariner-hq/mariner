-- Media requests — a non-admin wishlist inbox.
--
-- A request is never a catalog row: it is either a provider snapshot
-- ("provider") or the provider-unavailable fallback ("manual"). The admin
-- resolves it with added / declined / exists; Mariner itself never acquires
-- media.
--
-- Data lifecycle: a personal request has no identity without its requester,
-- so `requested_by` CASCADEs (named exception in ADR-074, registered in
-- scripts/adr/cascade-allowlist.txt). `resolved_by` is SET NULL so resolution
-- history survives an admin account deletion.
--
-- No per-user quotas or duplicate-pending constraints: v1 deliberately allows
-- duplicate requests and relies on the admin to decline extras.
CREATE TABLE media_requests (
    id              TEXT PRIMARY KEY,
    requested_by    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    source          TEXT NOT NULL CHECK (source IN ('provider', 'manual')),
    provider        TEXT,
    provider_id     TEXT,
    media_type      TEXT CHECK (media_type IN ('movie', 'tv')),
    title           TEXT NOT NULL,
    description     TEXT,
    overview        TEXT,
    year            INTEGER,
    poster_url      TEXT,
    runtime_minutes INTEGER,
    release_date    TEXT,
    content_rating  TEXT,
    vote_average    REAL,
    vote_count      INTEGER,
    note            TEXT,
    status          TEXT NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'added', 'declined', 'exists')),
    resolved_by     TEXT REFERENCES users(id) ON DELETE SET NULL,
    resolved_at     INTEGER,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    CHECK (length(trim(title)) > 0),
    CHECK (
        (source = 'provider'
         AND provider IS NOT NULL AND length(trim(provider)) > 0
         AND provider_id IS NOT NULL AND length(trim(provider_id)) > 0
         AND media_type IS NOT NULL)
        OR
        (source = 'manual'
         AND provider IS NULL AND provider_id IS NULL AND media_type IS NULL)
    ),
    CHECK (
        (status = 'pending' AND resolved_at IS NULL) OR
        (status <> 'pending' AND resolved_at IS NOT NULL)
    )
);

-- `id DESC` is part of each index so the list queries' newest-first
-- `(created_at DESC, id DESC)` order is served without a temp B-tree.
CREATE INDEX idx_media_requests_requester
    ON media_requests(requested_by, created_at DESC, id DESC);
CREATE INDEX idx_media_requests_status
    ON media_requests(status, created_at DESC, id DESC);
CREATE INDEX idx_media_requests_created
    ON media_requests(created_at DESC, id DESC);
