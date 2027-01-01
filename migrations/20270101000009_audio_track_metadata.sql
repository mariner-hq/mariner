ALTER TABLE media_audio_tracks ADD COLUMN title TEXT;
ALTER TABLE media_audio_tracks ADD COLUMN is_default INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media_audio_tracks ADD COLUMN commentary INTEGER NOT NULL DEFAULT 0;
ALTER TABLE media_audio_tracks ADD COLUMN visual_impaired INTEGER NOT NULL DEFAULT 0;
