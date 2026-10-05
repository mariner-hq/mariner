-- Store the primary video stream's average frame rate (e.g. 23.976) so the
-- UI can match subtitles timed for the user's actual media.
ALTER TABLE media_technical_info ADD COLUMN video_frame_rate REAL;
