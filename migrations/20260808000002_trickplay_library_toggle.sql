-- Per-library trickplay toggle (MAR-044, Milestone 4).
-- Defaults to 1 (enabled) so existing libraries continue generating
-- thumbnails; admins can disable individual libraries via DB.
ALTER TABLE libraries ADD COLUMN trickplay_enabled BOOLEAN NOT NULL DEFAULT 1;
