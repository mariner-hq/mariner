ALTER TABLE tv_shows ADD COLUMN poster_url TEXT;
ALTER TABLE tv_shows ADD COLUMN overview TEXT;
ALTER TABLE tv_shows ADD COLUMN year INTEGER;
ALTER TABLE tv_shows ADD COLUMN content_rating TEXT;

ALTER TABLE tv_seasons ADD COLUMN poster_url TEXT;
ALTER TABLE tv_seasons ADD COLUMN overview TEXT;
ALTER TABLE tv_seasons ADD COLUMN name TEXT;
