-- One fence and at most one retry receipt per viewer/item, including resets.
CREATE TABLE playback_sync (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (typeof(revision) = 'integer' AND revision > 0),
    receipt TEXT CHECK (length(receipt) <= 256),
    PRIMARY KEY (user_id, media_item_id)
) WITHOUT ROWID;

CREATE INDEX idx_playback_sync_item ON playback_sync(media_item_id);

INSERT INTO playback_sync (user_id, media_item_id, revision)
SELECT user_id, media_item_id, 1 FROM playback_state;

-- Cover legacy, stream-start and party writers, even identical same-second saves.
CREATE TRIGGER playback_sync_insert AFTER INSERT ON playback_state BEGIN
    INSERT INTO playback_sync (user_id, media_item_id, revision)
    VALUES (NEW.user_id, NEW.media_item_id, 1)
    ON CONFLICT(user_id, media_item_id) DO UPDATE SET revision = revision + 1, receipt = NULL;
END;

CREATE TRIGGER playback_sync_update AFTER UPDATE ON playback_state BEGIN
    UPDATE playback_sync SET revision = revision + 1, receipt = NULL
    WHERE user_id = NEW.user_id AND media_item_id = NEW.media_item_id;
END;

-- UPDATE only: a parent cascade may have already removed the fence.
CREATE TRIGGER playback_sync_delete AFTER DELETE ON playback_state BEGIN
    UPDATE playback_sync SET revision = revision + 1, receipt = NULL
    WHERE user_id = OLD.user_id AND media_item_id = OLD.media_item_id;
END;
