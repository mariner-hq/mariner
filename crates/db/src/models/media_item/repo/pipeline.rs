//! MediaItem repository — pipeline.

use super::*;

/// Find items in a library that need enrichment: no metadata row, or a bare
/// filename-title fallback (`provider = 'fallback'`) that is still awaiting a
/// real provider match. A fallback item is deliberately re-enqueued when its
/// file changes (`_since`), and on full catch-up passes, so a failed item is
/// never left as a bare id forever. Pushes the filter into SQL with a LEFT
/// JOIN so large libraries (50k+ items) don't materialise in memory.
pub async fn find_enrichable_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.missing_since IS NULL \
               AND (mm.media_item_id IS NULL OR mm.provider = 'fallback')",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find items that need enrichment **and were new or changed since `since`**
/// (a scan start time). The scanner stamps `created_at` on insert and
/// `updated_at` on size/mtime updates, so `since = scan start` selects exactly
/// the items touched by this scan. Used by the orchestrator's change-aware
/// enqueue: after a completed enrichment run, an unchanged re-scan enqueues
/// nothing — permanent failures are no longer replayed on every scan.
///
/// See docs/plans/scan-pipeline-status.md Step 7.
pub async fn find_enrichable_by_library_id_since(
    pool: &SqlitePool,
    library_id: LibraryId,
    since: i64,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.missing_since IS NULL \
               AND (mm.media_item_id IS NULL OR mm.provider = 'fallback') \
               AND (mi.created_at >= ?2 OR mi.updated_at >= ?2)",
    )
    .bind(library_id)
    .bind(since)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find media items in a library that need technical probing — items with no
/// `media_technical_info` row, or whose file mtime changed since they were last
/// probed. Mirrors `find_enrichable_by_library_id` for the probe pool: the
/// orchestrator enqueues only these items instead of every item, so a no-op
/// rescan does no per-item freshness reads.
pub async fn find_probe_needing_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             LEFT JOIN media_technical_info ti ON ti.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.missing_since IS NULL \
               AND (ti.media_item_id IS NULL OR ti.updated_at < mi.mtime)",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Season ids of a TV library with at least one probed episode — the
/// marker-analysis candidate set for the admin sweep (the freshness
/// predicate itself lives in `MarkerAnalysisService`, D-10).
pub async fn find_season_ids_needing_analysis(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<SeasonId>, ModelError> {
    let rows = sqlx::query_as::<_, (SeasonId,)>(
        "SELECT mi.season_id \
             FROM media_items mi \
             JOIN media_technical_info ti ON ti.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.season_id IS NOT NULL \
               AND mi.missing_since IS NULL \
               AND ti.duration_seconds IS NOT NULL \
             GROUP BY mi.season_id",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|(season_id,)| season_id).collect())
}

/// Count items missing a fresh trickplay sprite — the manual "generate now"
/// sweep's target set. The DB is the queue: probed (current probe) with a
/// video stream (a sprite requires one — audio-only items like music can
/// never generate), present on disk, in a trickplay-enabled library, and
/// without a trickplay row for the current file mtime. No in-memory task
/// list to lose on restart.
pub async fn count_trickplay_pending(
    pool: &SqlitePool,
    library_id: Option<&LibraryId>,
) -> Result<i64, ModelError> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN media_technical_info ti ON ti.media_item_id = mi.id \
         LEFT JOIN trickplay_data td ON td.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mi.missing_since IS NULL \
           AND l.trickplay_enabled = 1 \
           AND ti.video_codec IS NOT NULL \
           AND ti.updated_at >= mi.mtime \
           AND (td.media_item_id IS NULL OR td.source_mtime != mi.mtime)",
    );
    push_trickplay_library_scope(&mut builder, library_id);
    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find (up to `limit`) items missing a fresh trickplay sprite — the manual
/// "generate now" sweep's work list. Same predicate as
/// [`count_trickplay_pending`], capped so the enqueue stays a bounded batch.
pub async fn find_trickplay_pending(
    pool: &SqlitePool,
    library_id: Option<&LibraryId>,
    limit: i64,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
         FROM media_items mi \
         JOIN media_technical_info ti ON ti.media_item_id = mi.id \
         LEFT JOIN trickplay_data td ON td.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mi.missing_since IS NULL \
           AND l.trickplay_enabled = 1 \
           AND ti.video_codec IS NOT NULL \
           AND ti.updated_at >= mi.mtime \
           AND (td.media_item_id IS NULL OR td.source_mtime != mi.mtime)",
    );
    push_trickplay_library_scope(&mut builder, library_id);
    builder.push(" ORDER BY mi.path ");
    builder.push("LIMIT ");
    builder.push_bind(limit);
    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Append `AND mi.library_id = ?` when a library scope is given.
fn push_trickplay_library_scope(
    builder: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    library_id: Option<&LibraryId>,
) {
    if let Some(lid) = library_id {
        builder.push(" AND mi.library_id = ");
        builder.push_bind(lid);
    }
}

#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_enrichable_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN tv_seasons tvs ON tvs.id = mi.season_id \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE tvs.show_id = ?1 \
               AND mi.missing_since IS NULL \
               AND (mm.media_item_id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1)",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
/// falling back to the first episode of the next season (the lowest-numbered
/// season with a higher season number). Returns `None` when the given
/// episode is the last one of the show. Episodes with a NULL episode number
/// are excluded by the comparison.
///
/// Pure sequence resolution — it does not consult `playback_state`; the
/// caller (playback service) decides when an episode is "next up" (i.e. its
/// predecessor was completed).
pub async fn find_next_after_episode(
    pool: &SqlitePool,
    params: &NextEpisodeParams,
) -> Result<Option<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
         FROM media_items mi \
         JOIN tv_seasons ts ON ts.id = mi.season_id \
         WHERE ts.show_id = ?1 \
           AND (ts.season_number > ?2 OR (ts.season_number = ?2 AND mi.episode_number > ?3)) \
         ORDER BY ts.season_number, mi.episode_number \
         LIMIT 1",
    )
    .bind(params.show_id.clone())
    .bind(params.season_number)
    .bind(params.episode_number)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
