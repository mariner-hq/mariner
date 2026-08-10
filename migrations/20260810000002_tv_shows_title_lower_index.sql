CREATE INDEX IF NOT EXISTS idx_tv_shows_title_lower_lib ON tv_shows(LOWER(title), library_id);
