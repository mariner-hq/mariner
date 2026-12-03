//! WriteActor handlers — markers.

use super::*;

/// ffprobe's `tags.title` is attacker-controlled file metadata; capping it keeps
/// a hostile file from bloating the DB and every markers response.
const MAX_CHAPTER_TITLE_CHARS: usize = 512;

/// Chars, not bytes, so a multibyte title is never sliced mid-character.
fn capped_chapter_title(title: Option<&str>) -> Option<String> {
    title.map(|title| title.chars().take(MAX_CHAPTER_TITLE_CHARS).collect())
}

impl WriteActor {
    /// Every chapter becomes a `chapter` row, and chapters whose title
    /// classifies also yield an `intro`/`credits` row pointing back at it.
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
            let title = capped_chapter_title(chapter.title.as_deref());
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
            .bind(title)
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
    /// Delete that layer's rows of the kind, then insert `markers`.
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
    /// `attempt_count` is decided by the caller's [`AttemptCountOp`]: `Bump`
    /// resolves the current stored value here (single writer, so two concurrent
    /// failures can never read the same count), `Preserve` keeps it, and `Reset`
    /// writes 0.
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
        // Resolve the stored count before the upsert; the actor is the single
        // writer, so there is no read-then-write race.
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

#[cfg(test)]
mod tests {
    use super::{MAX_CHAPTER_TITLE_CHARS, capped_chapter_title};

    #[test]
    fn chapter_title_is_capped_at_the_character_limit() {
        let long = "a".repeat(MAX_CHAPTER_TITLE_CHARS + 50);
        assert_eq!(
            capped_chapter_title(Some(&long)).map(|t| t.chars().count()),
            Some(MAX_CHAPTER_TITLE_CHARS)
        );
    }

    #[test]
    fn chapter_title_is_preserved_below_the_limit_and_absent_stays_absent() {
        assert_eq!(
            capped_chapter_title(Some("Opening Credits")).as_deref(),
            Some("Opening Credits")
        );
        assert_eq!(capped_chapter_title(None), None);
    }

    #[test]
    fn chapter_title_cap_never_splits_a_multibyte_character() {
        let title = "é".repeat(MAX_CHAPTER_TITLE_CHARS + 10);
        let capped = capped_chapter_title(Some(&title)).expect("title");
        assert_eq!(capped.chars().count(), MAX_CHAPTER_TITLE_CHARS);
        assert!(capped.chars().all(|c| c == 'é'));
    }
}
