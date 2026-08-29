-- MAR-122: technical-info depth (profile / pix_fmt / color / audio details)
--
-- Extends the summary row so playback decisions stop guessing: bit-depth and
-- HDR detection (color_transfer/color_primaries) gate WI-8 tonemapping, and
-- audio channels/sample rate complete the primary-audio picture.
--
-- All columns nullable, matching the existing summary-row convention — ffprobe
-- can legitimately omit fields and audio-only files have no video columns.
-- Values come from the primary (first) video/audio stream, the same source as
-- the existing video_codec/audio_codec summary columns.

ALTER TABLE media_technical_info ADD COLUMN video_profile TEXT;
ALTER TABLE media_technical_info ADD COLUMN video_pix_fmt TEXT;
ALTER TABLE media_technical_info ADD COLUMN color_transfer TEXT;
ALTER TABLE media_technical_info ADD COLUMN color_primaries TEXT;
ALTER TABLE media_technical_info ADD COLUMN audio_channels INTEGER;
ALTER TABLE media_technical_info ADD COLUMN audio_sample_rate INTEGER;
