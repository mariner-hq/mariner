-- Add missing_since column to media_items for soft-delete tracking (MAR-005).
--
-- Per ADR-011, do not hard-delete rows for files that disappear from disk.
-- A NULL missing_since means the file is present. A Unix timestamp means
-- the file was not found on disk during that scan. If a previously-missing
-- file reappears, the scanner clears this back to NULL.
--
-- This is an additive migration on top of MAR-003's schema. It does not
-- modify any existing columns or constraints.

ALTER TABLE media_items ADD COLUMN missing_since INTEGER;

-- Speeds up present-vs-missing filtering (WHERE missing_since IS NULL / IS NOT NULL).
CREATE INDEX IF NOT EXISTS idx_media_items_missing_since ON media_items(missing_since);
