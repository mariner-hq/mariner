-- Admin watch-stats aggregates filter `user_id = ? AND completed = 1`; without
-- a composite index every aggregate scans all of the user's playback rows.
CREATE INDEX idx_playback_state_user_completed ON playback_state(user_id, completed);

-- The partial unique indexes on scheduled_tasks don't serve a bare
-- `kind = ?` lookup (schedule list); add a plain kind index.
CREATE INDEX idx_scheduled_tasks_kind ON scheduled_tasks(kind);
