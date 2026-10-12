-- MAR-070 — chapter browsing: persist the embedded chapter title.
-- Additive, nullable: intro/credits/detection/manual rows stay NULL.
ALTER TABLE media_markers ADD COLUMN title TEXT;
