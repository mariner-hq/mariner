-- Index for the admin health page: `find_needs_review` filters on
-- `needs_review = 1` and sorts by `updated_at` — without this index every
-- health request full-scans media_metadata.
CREATE INDEX idx_media_metadata_needs_review
    ON media_metadata(needs_review, updated_at);
