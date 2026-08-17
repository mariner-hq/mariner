-- Per-user activity-feed scoping (2026-08-17): standard users must only see
-- their own activity; admins see everything. The owning user id is extracted
-- from the event payload at insert time; events without a user (scans,
-- system events) store NULL and are visible to admins only. Existing rows
-- keep NULL (no backfill — the feed is a bounded, time-boxed log; historical
-- system rows were already visible to all and their payloads are unchanged).
ALTER TABLE activity_feed ADD COLUMN user_id TEXT;
