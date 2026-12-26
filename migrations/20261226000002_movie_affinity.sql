-- Provider-owned membership, independent of user-curated collections.
ALTER TABLE media_metadata ADD COLUMN franchise_id TEXT;
CREATE INDEX idx_movie_franchise ON media_metadata(provider, franchise_id, year, media_item_id)
    WHERE franchise_id IS NOT NULL;
CREATE INDEX idx_genre_affinity ON media_item_genres(genre_id, media_item_id);
CREATE INDEX idx_person_affinity ON media_item_cast(person_id, billing_order, media_item_id);
CREATE INDEX idx_movie_billing ON media_item_cast(media_item_id, billing_order, person_id);
