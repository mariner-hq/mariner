-- Keep the existing counter and identity, even when there is no resume
-- state. The default makes all existing rows visible without firing the
-- playback_sync update trigger or disturbing a pending retry receipt.
ALTER TABLE playback_state ADD COLUMN has_progress INTEGER NOT NULL DEFAULT 1
    CHECK (has_progress IN (0, 1));

CREATE VIEW playback_progress AS
SELECT id, user_id, media_item_id, position_seconds, duration_seconds,
       completed, play_count, created_at, updated_at
FROM playback_state WHERE has_progress = 1;

-- One duration aggregate per active UTC month, not an event log. Older
-- releases only retained the last duration and update time for each pair.
CREATE TABLE playback_watch_months (
    playback_id TEXT NOT NULL REFERENCES playback_state(id) ON DELETE CASCADE,
    month TEXT NOT NULL,
    watched_seconds REAL NOT NULL,
    PRIMARY KEY (playback_id, month)
) WITHOUT ROWID;

INSERT INTO playback_watch_months (playback_id, month, watched_seconds)
SELECT id, strftime('%Y-%m', updated_at, 'unixepoch'), duration_seconds * play_count
FROM playback_state WHERE play_count > 0;

CREATE TRIGGER playback_count_monotonic BEFORE UPDATE OF play_count ON playback_state
WHEN NEW.play_count < OLD.play_count OR typeof(NEW.play_count) <> 'integer' BEGIN
    SELECT RAISE(ABORT, 'invalid lifetime play count');
END;

CREATE TRIGGER playback_first_credit AFTER INSERT ON playback_state
WHEN NEW.play_count > 0 BEGIN
    INSERT INTO playback_watch_months (playback_id, month, watched_seconds)
    VALUES (NEW.id, strftime('%Y-%m', NEW.updated_at, 'unixepoch'), NEW.duration_seconds * NEW.play_count);
END;

CREATE TRIGGER playback_rewatch_credit AFTER UPDATE OF play_count ON playback_state
WHEN NEW.play_count > OLD.play_count BEGIN
    INSERT INTO playback_watch_months (playback_id, month, watched_seconds)
    VALUES (NEW.id, strftime('%Y-%m', NEW.updated_at, 'unixepoch'),
            NEW.duration_seconds * (NEW.play_count - OLD.play_count))
    ON CONFLICT(playback_id, month) DO UPDATE SET watched_seconds = watched_seconds + excluded.watched_seconds;
END;

-- Keep one row per title when summing plays, even across many months.
CREATE VIEW playback_lifetime AS
SELECT ps.user_id, ps.media_item_id, ps.play_count,
       (SELECT SUM(m.watched_seconds) FROM playback_watch_months m
        WHERE m.playback_id = ps.id) AS watched_seconds
FROM playback_state ps WHERE ps.play_count > 0;
