-- Extend media_metadata with additional provider fields.
--
-- Additive migration (does not modify existing columns or constraints).
-- provider_id: the external service's own identifier (e.g. TMDb ID "550").
-- release_date: ISO 8601 date string, more precise than the existing year column.
-- vote_average / vote_count: rating data from the provider.
-- genres, cast/crew: deferred to MAR-011.

ALTER TABLE media_metadata ADD COLUMN provider_id    TEXT;
ALTER TABLE media_metadata ADD COLUMN release_date   TEXT;
ALTER TABLE media_metadata ADD COLUMN vote_average   REAL;
ALTER TABLE media_metadata ADD COLUMN vote_count     INTEGER;
