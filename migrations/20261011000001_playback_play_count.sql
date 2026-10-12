-- Completed-viewing counter per (user, item).
--
-- playback_state keeps one resume row per pair, so a finished viewing used to
-- be indistinguishable from a rewatch: stats counted the row once. `play_count`
-- makes each completed viewing countable (1 on a first-watch completion, +1 on
-- every rewatch completion), while distinct-title counts stay derivable via
-- COUNT(*).
ALTER TABLE playback_state ADD COLUMN play_count INTEGER NOT NULL DEFAULT 0;

-- Backfill: an already-completed row represents exactly one finished viewing,
-- so it must not read as zero plays / zero watched seconds.
UPDATE playback_state SET play_count = 1 WHERE completed = 1;
