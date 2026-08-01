-- Add content_rating to media_metadata (MAR-023).
--
-- Additive migration (does not modify existing columns or constraints).
-- content_rating: free-text rating string (e.g. "PG-13", "TV-MA", "NC-17").
-- Deliberately free text, not an enum — rating systems vary by provider and
-- region, and values are stored verbatim as the provider returns them.
-- Normalization across providers/regions is unhandled (MAR-034's concern);
-- this migration only makes the data storable.

ALTER TABLE media_metadata ADD COLUMN content_rating TEXT;
