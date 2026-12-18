-- Scanner relink identity, present-only episode uniqueness, collision records,
-- and provider episode gaps for Media Health.

-- `(device_id, inode)` is the strong Unix rename/move identity; NULL on
-- platforms where no inode is available (size+mtime fallback is used there).
ALTER TABLE media_items ADD COLUMN device_id INTEGER;
ALTER TABLE media_items ADD COLUMN inode INTEGER;

CREATE INDEX idx_media_items_identity
    ON media_items(device_id, inode)
    WHERE device_id IS NOT NULL AND inode IS NOT NULL;

-- A missing row is historical: it no longer reserves the episode slot. Only
-- two present files can collide.
DROP INDEX idx_media_items_season_episode;
CREATE UNIQUE INDEX idx_media_items_season_episode
    ON media_items(season_id, episode_number)
    WHERE season_id IS NOT NULL AND missing_since IS NULL;

-- A scan-derived record of two present files claiming the same episode slot.
-- Refreshed on every scan of the library; deleting the winner or the library
-- clears the row.
CREATE TABLE scan_collisions (
    library_id     TEXT NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    winner_item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    loser_path     TEXT NOT NULL,
    season_id      TEXT NOT NULL,
    episode_number INTEGER NOT NULL,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL,
    PRIMARY KEY (library_id, loser_path)
);

CREATE INDEX idx_scan_collisions_library_id ON scan_collisions(library_id);

-- Provider episodes that the show's local library does not currently cover,
-- refreshed by each show enrichment write. The health page combines this with
-- the live count of present local episodes lacking real metadata.
CREATE TABLE show_provider_episode_gaps (
    show_id        TEXT NOT NULL REFERENCES tv_shows(id) ON DELETE CASCADE,
    season_number  INTEGER NOT NULL,
    episode_number INTEGER NOT NULL,
    name           TEXT,
    provider       TEXT,
    updated_at     INTEGER NOT NULL,
    PRIMARY KEY (show_id, season_number, episode_number)
);

CREATE INDEX idx_show_provider_episode_gaps_show_id
    ON show_provider_episode_gaps(show_id);
