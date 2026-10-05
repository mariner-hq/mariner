//! WriteActor handlers — probe.

use super::*;

impl WriteActor {
    pub(super) async fn execute_probe_item(
        &mut self,
        item_id: ItemId,
        probed: &ProbedTechnicalInfo,
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let id = MediaTechnicalInfoId::new();
        sqlx::query(
            "INSERT INTO media_technical_info \
                 (id, media_item_id, container, video_codec, video_profile, \
                  video_pix_fmt, color_transfer, color_primaries, \
                  audio_codec, audio_channels, audio_sample_rate, \
                  resolution_width, resolution_height, video_frame_rate, duration_seconds, \
                  created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17) \
                 ON CONFLICT(media_item_id) DO UPDATE SET \
                 container = excluded.container, \
                 video_codec = excluded.video_codec, \
                 video_profile = excluded.video_profile, \
                 video_pix_fmt = excluded.video_pix_fmt, \
                 color_transfer = excluded.color_transfer, \
                 color_primaries = excluded.color_primaries, \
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
            sqlx::query(
                "INSERT INTO media_audio_tracks \
                     (id, media_item_id, track_index, codec, language, channels, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .bind(MediaAudioTrackId::new())
            .bind(&item_id)
            .bind(track.track_index)
            .bind(&track.codec)
            .bind(&track.language)
            .bind(track.channels)
            .bind(now)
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

        // Embedded markers: replace the whole embedded layer for the item,
        // then insert each chapter, and for classified chapters an
        // intro/credits row derived from it (D-3 provenance). Source-scoped
        // delete keeps detection/manual rows untouched (D-2).
        self.execute_replace_embedded_markers(&item_id, probed, now)
            .await?;

        Ok(())
    }
}
