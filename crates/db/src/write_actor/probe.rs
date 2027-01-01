use super::*;

impl WriteActor {
    pub(super) async fn execute_probe_item(
        &mut self,
        item_id: ItemId,
        probed: &ProbedTechnicalInfo,
        source_mtime: i64,
        source_size: i64,
        probe_version: i64,
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let id = MediaTechnicalInfoId::new();
        sqlx::query(
            "INSERT INTO media_technical_info \
                 (id, media_item_id, container, video_codec, video_profile, \
                  video_pix_fmt, color_transfer, color_primaries, \
                  color_space, color_range, mastering_display, \
                  max_content_light_level, max_frame_average_light_level, \
                  dolby_vision_profile, dolby_vision_level, \
                  audio_codec, audio_channels, audio_sample_rate, \
                  resolution_width, resolution_height, video_frame_rate, duration_seconds, \
                  created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                         ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24) \
                 ON CONFLICT(media_item_id) DO UPDATE SET \
                 container = excluded.container, \
                 video_codec = excluded.video_codec, \
                 video_profile = excluded.video_profile, \
                 video_pix_fmt = excluded.video_pix_fmt, \
                 color_transfer = excluded.color_transfer, \
                 color_primaries = excluded.color_primaries, \
                 color_space = excluded.color_space, \
                 color_range = excluded.color_range, \
                 mastering_display = excluded.mastering_display, \
                 max_content_light_level = excluded.max_content_light_level, \
                 max_frame_average_light_level = excluded.max_frame_average_light_level, \
                 dolby_vision_profile = excluded.dolby_vision_profile, \
                 dolby_vision_level = excluded.dolby_vision_level, \
                 audio_codec = excluded.audio_codec, \
                 audio_channels = excluded.audio_channels, \
                 audio_sample_rate = excluded.audio_sample_rate, \
                 resolution_width = excluded.resolution_width, \
                 resolution_height = excluded.resolution_height, \
                 video_frame_rate = excluded.video_frame_rate, \
                 duration_seconds = excluded.duration_seconds, \
                 updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(&item_id)
        .bind(&probed.container)
        .bind(&probed.video_codec)
        .bind(&probed.video_profile)
        .bind(&probed.video_pix_fmt)
        .bind(&probed.color_transfer)
        .bind(&probed.color_primaries)
        .bind(&probed.color_space)
        .bind(&probed.color_range)
        .bind(&probed.mastering_display)
        .bind(probed.max_content_light_level)
        .bind(probed.max_frame_average_light_level)
        .bind(probed.dolby_vision_profile)
        .bind(probed.dolby_vision_level)
        .bind(&probed.audio_codec)
        .bind(probed.audio_channels)
        .bind(probed.audio_sample_rate)
        .bind(probed.resolution_width)
        .bind(probed.resolution_height)
        .bind(probed.video_frame_rate)
        .bind(probed.duration_seconds)
        .bind(now)
        .bind(now)
        .execute(&mut self.conn)
        .await?;

        sqlx::query("DELETE FROM media_audio_tracks WHERE media_item_id = ?1")
            .bind(&item_id)
            .execute(&mut self.conn)
            .await?;

        for track in &probed.audio_tracks {
            let id = MediaAudioTrackId::new();
            sqlx::query!(
                "INSERT INTO media_audio_tracks \
                     (id, media_item_id, track_index, codec, language, channels, created_at, \
                      title, is_default, commentary, visual_impaired) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                id,
                item_id,
                track.track_index,
                track.codec,
                track.language,
                track.channels,
                now,
                track.title,
                track.is_default,
                track.commentary,
                track.visual_impaired
            )
            .execute(&mut self.conn)
            .await?;
        }

        sqlx::query("DELETE FROM subtitles WHERE media_item_id = ?1 AND source = 'embedded'")
            .bind(&item_id)
            .execute(&mut self.conn)
            .await?;

        for track in &probed.subtitle_tracks {
            let format = track
                .codec
                .as_deref()
                .map(mariner_types::subtitle::format_from_codec)
                .unwrap_or(mariner_types::subtitle::SubtitleFormat::Unsupported);
            let label = mariner_types::subtitle::format_label(format, track.codec.as_deref());
            sqlx::query(
                "INSERT INTO subtitles \
                     (id, media_item_id, language, title, format, source, forced, is_default, \
                      hearing_impaired, track_index, file_path, converted_path, provider, \
                      provider_file_id, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'embedded', ?6, ?7, ?8, ?9, \
                             NULL, NULL, NULL, NULL, ?10, ?11)",
            )
            .bind(SubtitleId::new())
            .bind(&item_id)
            .bind(&track.language)
            .bind(&track.title)
            .bind(&label)
            .bind(if track.forced { 1 } else { 0 })
            .bind(if track.is_default { 1 } else { 0 })
            .bind(if track.hearing_impaired { 1 } else { 0 })
            .bind(track.track_index)
            .bind(now)
            .bind(now)
            .execute(&mut self.conn)
            .await?;
        }

        // The probe data and its `ok` verdict are one atomic outcome.
        sqlx::query(
            "INSERT INTO media_probe_state \
                 (media_item_id, state, last_error, attempt_count, source_mtime, \
                  source_size, probe_version, checked_at, created_at, updated_at) \
             VALUES (?1, 'ok', NULL, 0, ?2, ?3, ?4, ?5, ?5, ?5) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
                 state = 'ok', \
                 last_error = NULL, \
                 attempt_count = 0, \
                 source_mtime = excluded.source_mtime, \
                 source_size = excluded.source_size, \
                 probe_version = excluded.probe_version, \
                 checked_at = excluded.checked_at, \
                 updated_at = excluded.updated_at",
        )
        .bind(&item_id)
        .bind(source_mtime)
        .bind(source_size)
        .bind(probe_version)
        .bind(now)
        .execute(&mut self.conn)
        .await?;

        // Replace the whole embedded layer, then insert each chapter plus, for
        // classified chapters, an intro/credits row derived from it. The
        // source-scoped delete leaves detection/manual rows untouched.
        self.execute_replace_embedded_markers(&item_id, probed, now)
            .await?;

        Ok(())
    }

    pub(super) async fn execute_record_probe_failure(
        &mut self,
        item_id: ItemId,
        source_mtime: i64,
        source_size: i64,
        probe_version: i64,
        error: &str,
    ) -> Result<u64, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let result = sqlx::query(
            "INSERT INTO media_probe_state \
                 (media_item_id, state, last_error, attempt_count, source_mtime, \
                  source_size, probe_version, checked_at, created_at, updated_at) \
             VALUES (?1, 'failed', ?2, 1, ?3, ?4, ?5, ?6, ?6, ?6) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
                 state = 'failed', \
                 last_error = excluded.last_error, \
                 attempt_count = CASE \
                     WHEN media_probe_state.source_mtime = excluded.source_mtime \
                      AND media_probe_state.source_size = excluded.source_size \
                      AND media_probe_state.probe_version = excluded.probe_version \
                     THEN media_probe_state.attempt_count + 1 \
                     ELSE 1 \
                 END, \
                 source_mtime = excluded.source_mtime, \
                 source_size = excluded.source_size, \
                 probe_version = excluded.probe_version, \
                 checked_at = excluded.checked_at, \
                 updated_at = excluded.updated_at",
        )
        .bind(&item_id)
        .bind(error)
        .bind(source_mtime)
        .bind(source_size)
        .bind(probe_version)
        .bind(now)
        .execute(&mut self.conn)
        .await?;

        Ok(result.rows_affected())
    }
}
