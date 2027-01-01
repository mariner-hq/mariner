use super::*;

/// Items needing enrichment: no metadata row, or a bare filename-title fallback
/// (`provider = 'fallback'`) awaiting a real match. Fallback items are re-enqueued
/// when the file changes and on full catch-up passes so a failed item is never
/// left bare forever; the filter runs in SQL so large libraries stay in memory-bounded.
pub async fn find_enrichable_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as!(
        MediaItem,
        "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.missing_since AS \"missing_since?: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.album_id AS \"album_id?: AlbumId\", \
                mi.track_number AS \"track_number?: i64\", \
                mi.created_at AS \"created_at!: i64\", \
                mi.updated_at AS \"updated_at!: i64\" \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.library_id = ?1 \
           AND mi.missing_since IS NULL \
           AND (mm.media_item_id IS NULL OR mm.provider = 'fallback')",
        library_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Items needing enrichment that were new or changed since `since` (a scan start):
/// insert stamps `created_at` and size/mtime updates stamp `updated_at`, so the
/// window selects exactly what this scan touched and an unchanged rescan enqueues
/// nothing.
pub async fn find_enrichable_by_library_id_since(
    pool: &SqlitePool,
    library_id: LibraryId,
    since: i64,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as!(
        MediaItem,
        "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.missing_since AS \"missing_since?: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.album_id AS \"album_id?: AlbumId\", \
                mi.track_number AS \"track_number?: i64\", \
                mi.created_at AS \"created_at!: i64\", \
                mi.updated_at AS \"updated_at!: i64\" \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.library_id = ?1 \
           AND mi.missing_since IS NULL \
           AND (mm.media_item_id IS NULL OR mm.provider = 'fallback') \
           AND (mi.created_at >= ?2 OR mi.updated_at >= ?2)",
        library_id,
        since
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Items needing technical probing — no `media_technical_info` row, or the file
/// mtime moved past the stored probe. The orchestrator enqueues only these, so a
/// no-op rescan does no per-item freshness reads.
pub async fn find_probe_needing_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as!(
        MediaItem,
        "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.missing_since AS \"missing_since?: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.album_id AS \"album_id?: AlbumId\", \
                mi.track_number AS \"track_number?: i64\", \
                mi.created_at AS \"created_at!: i64\", \
                mi.updated_at AS \"updated_at!: i64\" \
         FROM media_items mi \
         LEFT JOIN media_technical_info ti ON ti.media_item_id = mi.id \
         WHERE mi.library_id = ?1 \
           AND mi.missing_since IS NULL \
           AND (ti.media_item_id IS NULL OR ti.updated_at < mi.mtime)",
        library_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Filter shared by the scan probe candidate count and page queries: the
/// freshness predicate plus the per-item retry budget (`media_probe_state`).
#[derive(Debug, Clone)]
pub struct ProbeCandidateFilter {
    pub library_id: LibraryId,
    pub probe_version: i64,
    pub now: i64,
    pub max_attempts: i64,
    pub backoff_base_seconds: i64,
    pub backoff_cap_seconds: i64,
}

/// Count probe candidates after the retry budget, matching the page query so a
/// scan's progress total cannot drift from the rows the bulk job visits. The
/// retry expression mirrors `probe_state::background_retry_due` and
/// `probe_backoff_seconds` in core.
pub async fn count_probe_needing_by_library_id(
    pool: &SqlitePool,
    filter: &ProbeCandidateFilter,
) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" \
         FROM media_items mi \
         LEFT JOIN media_technical_info ti ON ti.media_item_id = mi.id \
         LEFT JOIN media_probe_state ps ON ps.media_item_id = mi.id \
         WHERE mi.library_id = ?1 \
           AND mi.missing_since IS NULL \
           AND (ti.media_item_id IS NULL OR ti.updated_at < mi.mtime \
                OR ps.media_item_id IS NULL OR ps.probe_version != ?2 \
                OR ps.source_mtime != mi.mtime OR ps.source_size != mi.size OR ps.state = 'failed') \
           AND ( \
             ps.media_item_id IS NULL \
             OR ps.state != 'failed' \
             OR ps.source_mtime != mi.mtime \
             OR ps.source_size != mi.size \
             OR ps.probe_version != ?2 \
             OR ( \
               ps.attempt_count < ?3 \
               AND ?4 >= ps.checked_at + MIN(?5 * (1 << MAX(MIN(ps.attempt_count - 1, 10), 0)), ?6) \
             ) \
           )",
        filter.library_id,
        filter.probe_version,
        filter.max_attempts,
        filter.now,
        filter.backoff_base_seconds,
        filter.backoff_cap_seconds
    )
    .fetch_one(pool)
    .await
    .map_err(ModelError::from)
}

/// One keyset page of probe candidates in stable `(path, id)` order. The cursor
/// advances past rows the bulk job has already visited; removing a row from the
/// pending set (probed or failed terminally) never shifts the next page. Uses
/// the same retry-budget predicate as the count query and the Rust probe-state
/// rule.
pub async fn find_probe_needing_page_by_library_id(
    pool: &SqlitePool,
    filter: &ProbeCandidateFilter,
    after: Option<(&str, &str)>,
    limit: i64,
) -> Result<Vec<MediaItem>, ModelError> {
    let after_path = after.map(|(path, _)| path);
    let after_id = after.map(|(_, id)| id);
    sqlx::query_as!(
        MediaItem,
        "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.missing_since AS \"missing_since?: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.album_id AS \"album_id?: AlbumId\", \
                mi.track_number AS \"track_number?: i64\", \
                mi.created_at AS \"created_at!: i64\", \
                mi.updated_at AS \"updated_at!: i64\" \
         FROM media_items mi \
         LEFT JOIN media_technical_info ti ON ti.media_item_id = mi.id \
         LEFT JOIN media_probe_state ps ON ps.media_item_id = mi.id \
         WHERE mi.library_id = ?1 \
           AND mi.missing_since IS NULL \
           AND (ti.media_item_id IS NULL OR ti.updated_at < mi.mtime \
                OR ps.media_item_id IS NULL OR ps.probe_version != ?2 \
                OR ps.source_mtime != mi.mtime OR ps.source_size != mi.size OR ps.state = 'failed') \
           AND ( \
             ps.media_item_id IS NULL \
             OR ps.state != 'failed' \
             OR ps.source_mtime != mi.mtime \
             OR ps.source_size != mi.size \
             OR ps.probe_version != ?2 \
             OR ( \
               ps.attempt_count < ?3 \
               AND ?4 >= ps.checked_at + MIN(?5 * (1 << MAX(MIN(ps.attempt_count - 1, 10), 0)), ?6) \
             ) \
           ) \
           AND (?7 IS NULL OR mi.path > ?7 OR (mi.path = ?7 AND mi.id > ?8)) \
         ORDER BY mi.path ASC, mi.id ASC \
         LIMIT ?9",
        filter.library_id,
        filter.probe_version,
        filter.max_attempts,
        filter.now,
        filter.backoff_base_seconds,
        filter.backoff_cap_seconds,
        after_path,
        after_id,
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Season ids of a TV library with at least one probed episode — the marker
/// analysis candidate set (the freshness predicate lives in the service).
pub async fn find_season_ids_needing_analysis(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<SeasonId>, ModelError> {
    sqlx::query_scalar!(
        "SELECT mi.season_id AS \"season_id!: SeasonId\" \
             FROM media_items mi \
             JOIN media_technical_info ti ON ti.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.season_id IS NOT NULL \
               AND mi.missing_since IS NULL \
               AND ti.duration_seconds IS NOT NULL \
             GROUP BY mi.season_id",
        library_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count items missing a fresh trickplay sprite. The DB is the queue: probed with a
/// video stream (a sprite needs one), present, trickplay-enabled, and without a
/// sprite for the current mtime — no in-memory list to lose on restart.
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

/// Up to `limit` items missing a fresh trickplay sprite — the manual "generate
/// now" work list; same predicate as [`count_trickplay_pending`], capped.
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
    sqlx::query_as!(
        MediaItem,
        "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.missing_since AS \"missing_since?: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.album_id AS \"album_id?: AlbumId\", \
                mi.track_number AS \"track_number?: i64\", \
                mi.created_at AS \"created_at!: i64\", \
                mi.updated_at AS \"updated_at!: i64\" \
         FROM media_items mi \
         JOIN tv_seasons tvs ON tvs.id = mi.season_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE tvs.show_id = ?1 \
           AND mi.missing_since IS NULL \
           AND (mm.media_item_id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1)",
        show_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
/// The next episode after a (season, episode) point, falling back to the first
/// episode of the next season; `None` when it is the show's last episode. Pure
/// sequence resolution — playback state decides whether it is "next up".
pub async fn find_next_after_episode(
    pool: &SqlitePool,
    params: &NextEpisodeParams,
) -> Result<Option<MediaItem>, ModelError> {
    adjacent_episode(pool, params, EpisodeDirection::Next).await
}

#[derive(Clone, Copy, Debug)]
pub enum EpisodeDirection {
    Previous,
    Next,
}

pub async fn adjacent_episode(
    pool: &SqlitePool,
    params: &EpisodePosition,
    direction: EpisodeDirection,
) -> Result<Option<MediaItem>, ModelError> {
    // Keep both index-friendly orderings statically checked by SQLx.
    macro_rules! lookup {
        ($sequence:literal) => {
            sqlx::query_as!(
                MediaItem,
                "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.missing_since AS \"missing_since?: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.album_id AS \"album_id?: AlbumId\", \
                mi.track_number AS \"track_number?: i64\", \
                mi.created_at AS \"created_at!: i64\", \
                mi.updated_at AS \"updated_at!: i64\" \
         FROM media_items mi \
         JOIN tv_seasons ts ON ts.id = mi.season_id \
         WHERE ts.show_id = ?1 \
           AND mi.missing_since IS NULL \
           AND mi.episode_number IS NOT NULL \
           AND "
                    + $sequence
                    + " LIMIT 1",
                params.show_id.clone(),
                params.season_number,
                params.episode_number
            )
            .fetch_optional(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))
        };
    }
    match direction {
        EpisodeDirection::Next => lookup!(
            "(ts.season_number > ?2 OR (ts.season_number = ?2 AND mi.episode_number > ?3)) \
             ORDER BY ts.season_number, mi.episode_number"
        ),
        EpisodeDirection::Previous => lookup!(
            "(ts.season_number < ?2 OR (ts.season_number = ?2 AND mi.episode_number < ?3)) \
             ORDER BY ts.season_number DESC, mi.episode_number DESC"
        ),
    }
}
