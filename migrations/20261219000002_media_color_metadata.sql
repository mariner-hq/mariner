-- Extend the probed technical summary with full color metadata and HDR side
-- data so playback can decide HDR tone-mapping/HDR output from stored values
-- instead of re-probing. All columns are additive and nullable.
ALTER TABLE media_technical_info ADD COLUMN color_space TEXT;
ALTER TABLE media_technical_info ADD COLUMN color_range TEXT;
ALTER TABLE media_technical_info ADD COLUMN mastering_display TEXT;
ALTER TABLE media_technical_info ADD COLUMN max_content_light_level INTEGER;
ALTER TABLE media_technical_info ADD COLUMN max_frame_average_light_level INTEGER;
ALTER TABLE media_technical_info ADD COLUMN dolby_vision_profile INTEGER;
ALTER TABLE media_technical_info ADD COLUMN dolby_vision_level INTEGER;
