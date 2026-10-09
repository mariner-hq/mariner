//! WriteActor handlers — markers.

use super::*;

impl WriteActor {
    /// Replace the item's `embedded` markers from a probe result: every chapter
    /// becomes a `chapter` row; chapters whose title classifies (D-3) also
    /// yield an `intro`/`credits` row pointing back at their chapter row.
    pub(super) async fn execute_replace_embedded_markers(
        &mut self,
        item_id: &ItemId,
        probed: &ProbedTechnicalInfo,
        now: i64,
    ) -> Result<(), WriteError> {
        sqlx::query("DELETE FROM media_markers WHERE media_item_id = ?1 AND source = 'embedded'")
            .bind(item_id)
            .execute(&mut self.conn)
            .await?;

        for chapter in &probed.chapters {
            let chapter_id = MediaMarkerId::new();
            let classification = classify_chapter(chapter);
            sqlx::query(
                "INSERT INTO media_markers \
                     (id, media_item_id, kind, start_seconds, end_seconds, title, source, \
                      confidence, derived_from_chapter_id, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )
            .bind(&chapter_id)
            .bind(item_id)
            .bind(MarkerKind::Chapter)
            .bind(chapter.start_seconds)
            .bind(chapter.end_seconds)
            .bind(chapter.title.as_deref())
            .bind(MarkerSource::Embedded)
            .bind(Option::<f64>::None)
            .bind(Option::<MediaMarkerId>::None)
            .bind(now)
            .bind(now)
            .execute(&mut self.conn)
            .await?;

            if let (Some(kind), Some(end_seconds)) = (classification, chapter.end_seconds) {
                sqlx::query(
                    "INSERT INTO media_markers \
                         (id, media_item_id, kind, start_seconds, end_seconds, source, \
                          confidence, derived_from_chapter_id, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )
                .bind(MediaMarkerId::new())
                .bind(item_id)
                .bind(kind)
                .bind(chapter.start_seconds)
                .bind(end_seconds)
                .bind(MarkerSource::Embedded)
                .bind(0.9)
                .bind(&chapter_id)
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
            }
        }
        Ok(())
    }
    /// Replace one (item, kind, source) marker layer with the given rows
    /// (D-2). Deletes that layer's rows of the kind, then inserts `markers`.
    pub(super) async fn execute_replace_markers(
        &mut self,
        item_id: ItemId,
        kind: MarkerKind,
        source: MarkerSource,
        markers: &[NewMarker],
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        sqlx::query(
            "DELETE FROM media_markers WHERE media_item_id = ?1 AND kind = ?2 AND source = ?3",
        )
        .bind(&item_id)
        .bind(kind)
        .bind(source)
        .execute(&mut self.conn)
        .await?;

        for marker in markers {
            sqlx::query(
                "INSERT INTO media_markers \
                     (id, media_item_id, kind, start_seconds, end_seconds, source, \
                      confidence, derived_from_chapter_id, detection_method, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )
            .bind(MediaMarkerId::new())
            .bind(&item_id)
            .bind(marker.kind)
            .bind(marker.start_seconds)
            .bind(marker.end_seconds)
            .bind(marker.source)
            .bind(marker.confidence)
            .bind(&marker.derived_from_chapter_id)
            .bind(marker.detection_method)
            .bind(now)
            .bind(now)
            .execute(&mut self.conn)
            .await?;
        }
        Ok(())
    }
    /// Delete every `manual` row of the kind — restoring the automatic
    /// (embedded/detection) markers without touching them (D-2).
    pub(super) async fn execute_clear_manual_markers(
        &mut self,
        item_id: ItemId,
        kind: MarkerKind,
    ) -> Result<(), WriteError> {
        sqlx::query(
            "DELETE FROM media_markers WHERE media_item_id = ?1 AND kind = ?2 AND source = 'manual'",
        )
        .bind(&item_id)
        .bind(kind)
        .execute(&mut self.conn)
        .await?;
        Ok(())
    }
    /// Upsert the per-(show, season) analysis record (D-7). `attempt_count`
    /// semantics are decided by the caller via [`AttemptCountOp`]: `Bump`
    /// resolves the CURRENT stored value here (single-writer actor, so two
    /// concurrent failures can never both read the same count); `Preserve`
    /// keeps it; `Reset` writes 0.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_upsert_marker_analysis(
        &mut self,
        show_id: &ShowId,
        season_id: &SeasonId,
        status: AnalysisStatus,
        episode_set_hash: &str,
        episode_count: i64,
        algorithm_version: i64,
        intro_found: bool,
        credits_found: bool,
        last_error: Option<&str>,
        analyzed_at: Option<i64>,
        attempt_count: AttemptCountOp,
        now: i64,
    ) -> Result<(), WriteError> {
        // attempt_count needs the CURRENT stored value for Preserve/Bump —
        // resolve it before the upsert (single-writer actor, so no race).
        let stored_attempts: Option<i64> =
            sqlx::query_as("SELECT attempt_count FROM marker_analysis WHERE season_id = ?1")
                .bind(season_id)
                .fetch_optional(&mut self.conn)
                .await?
                .map(|(n,)| n);
        let attempt_count = match attempt_count {
            AttemptCountOp::Reset => 0,
            AttemptCountOp::Preserve => stored_attempts.unwrap_or(0),
            AttemptCountOp::Bump => stored_attempts.unwrap_or(0) + 1,
        };

        sqlx::query(
            "INSERT INTO marker_analysis \
                 (show_id, season_id, status, episode_set_hash, episode_count, \
                  algorithm_version, intro_found, credits_found, last_error, \
                  attempt_count, analyzed_at, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
                 ON CONFLICT(show_id, season_id) DO UPDATE SET \
                 status = excluded.status, \
                 episode_set_hash = excluded.episode_set_hash, \
                 episode_count = excluded.episode_count, \
                 algorithm_version = excluded.algorithm_version, \
                 intro_found = excluded.intro_found, \
                 credits_found = excluded.credits_found, \
                 last_error = excluded.last_error, \
                 attempt_count = excluded.attempt_count, \
                 analyzed_at = excluded.analyzed_at, \
                 updated_at = excluded.updated_at",
        )
        .bind(show_id)
        .bind(season_id)
        .bind(status)
        .bind(episode_set_hash)
        .bind(episode_count)
        .bind(algorithm_version)
        .bind(intro_found)
        .bind(credits_found)
        .bind(last_error)
        .bind(attempt_count)
        .bind(analyzed_at)
        .bind(now)
        .bind(now)
        .execute(&mut self.conn)
        .await?;
        Ok(())
    }
}
