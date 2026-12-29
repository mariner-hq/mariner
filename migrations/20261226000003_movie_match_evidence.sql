-- The registry is historical and has one owner per remote key. A second
-- edition can report the same bridge, so retain the current match's own
-- evidence on its metadata row. No inferred backfill from older claims.
ALTER TABLE media_metadata ADD COLUMN movie_match_evidence TEXT
    CHECK (movie_match_evidence IS NULL OR json_valid(movie_match_evidence));
