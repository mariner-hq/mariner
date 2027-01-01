use super::health::ShowHealthItem;
use super::model::TvShow;
use crate::models::error::ModelError;
use crate::models::media_item::{push_metadata_present_show, push_show_library_filter};
use crate::models::media_metadata::push_content_rating_filter_on;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{LibraryId, ShowId};
use mariner_types::ContentRestriction;
use sqlx::SqlitePool;

/// All presentable shows across every library, ordered by title. Shows without
/// usable metadata or a presentable episode are hidden.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<TvShow>, ModelError> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, created_at, updated_at \
             FROM tv_shows ts WHERE 1 = 1",
    );
    push_metadata_present_show(&mut builder);
    builder.push(" ORDER BY ts.title");
    builder
        .build_query_as::<TvShow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Apply grants and presentation rules before taking the page and lookahead.
pub async fn find_page(
    pool: &SqlitePool,
    library: Option<LibraryId>,
    allowed: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
    page: mariner_types::PageWindow,
) -> Result<Vec<TvShow>, ModelError> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, created_at, updated_at \
             FROM tv_shows ts WHERE 1 = 1",
    );
    push_metadata_present_show(&mut builder);
    if let Some(id) = library {
        builder.push(" AND ts.library_id = ").push_bind(id);
    }
    push_show_library_filter(&mut builder, allowed);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    builder.push(" ORDER BY ts.title, ts.id LIMIT ");
    builder.push_bind(page.fetch_limit());
    builder.push(" OFFSET ").push_bind(page.offset());
    builder
        .build_query_as::<TvShow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_by_id(pool: &SqlitePool, id: ShowId) -> Result<TvShow, ModelError> {
    sqlx::query_as!(
        TvShow,
        "SELECT id AS \"id!: ShowId\", library_id AS \"library_id!: LibraryId\", \
                title AS \"title!: String\", provider_id AS \"provider_id?: String\", \
                provider AS \"provider?: String\", poster_url AS \"poster_url?: String\", \
                backdrop_url AS \"backdrop_url?: String\", overview AS \"overview?: String\", \
                year AS \"year?: i64\", content_rating AS \"content_rating?: String\", \
                status AS \"status?: String\", original_language AS \"original_language?: String\", \
                original_country AS \"original_country?: String\", \
                original_network AS \"original_network?: String\", \
                first_aired AS \"first_aired?: i64\", last_aired AS \"last_aired?: i64\", \
                next_aired AS \"next_aired?: i64\", \
                average_runtime AS \"average_runtime?: i64\", score AS \"score?: f64\", \
                mariner_score AS \"mariner_score?: f64\", \
                mariner_popularity AS \"mariner_popularity?: f64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
             FROM tv_shows WHERE id = ?1",
        &id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::TvShowNotFound(id.to_string()))
}

pub async fn find_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as!(
        TvShow,
        "SELECT id AS \"id!: ShowId\", library_id AS \"library_id!: LibraryId\", \
                title AS \"title!: String\", provider_id AS \"provider_id?: String\", \
                provider AS \"provider?: String\", poster_url AS \"poster_url?: String\", \
                backdrop_url AS \"backdrop_url?: String\", overview AS \"overview?: String\", \
                year AS \"year?: i64\", content_rating AS \"content_rating?: String\", \
                status AS \"status?: String\", original_language AS \"original_language?: String\", \
                original_country AS \"original_country?: String\", \
                original_network AS \"original_network?: String\", \
                first_aired AS \"first_aired?: i64\", last_aired AS \"last_aired?: i64\", \
                next_aired AS \"next_aired?: i64\", \
                average_runtime AS \"average_runtime?: i64\", score AS \"score?: f64\", \
                mariner_score AS \"mariner_score?: f64\", \
                mariner_popularity AS \"mariner_popularity?: f64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
             FROM tv_shows WHERE library_id = ?1 ORDER BY title",
        library_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a TV show by title and library, returning `None` if no match.
///
/// Both write and lookup normalize with the shared Rust `normalize_name` and
/// compare `title_key`, so non-ASCII casing matches identically everywhere.
pub async fn find_by_title_and_library(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    title: &str,
    library_id: LibraryId,
) -> Result<Option<TvShow>, ModelError> {
    let title_key = mariner_types::normalize_name(title);
    sqlx::query_as!(
        TvShow,
        "SELECT id AS \"id!: ShowId\", library_id AS \"library_id!: LibraryId\", \
                title AS \"title!: String\", provider_id AS \"provider_id?: String\", \
                provider AS \"provider?: String\", poster_url AS \"poster_url?: String\", \
                backdrop_url AS \"backdrop_url?: String\", overview AS \"overview?: String\", \
                year AS \"year?: i64\", content_rating AS \"content_rating?: String\", \
                status AS \"status?: String\", original_language AS \"original_language?: String\", \
                original_country AS \"original_country?: String\", \
                original_network AS \"original_network?: String\", \
                first_aired AS \"first_aired?: i64\", last_aired AS \"last_aired?: i64\", \
                next_aired AS \"next_aired?: i64\", \
                average_runtime AS \"average_runtime?: i64\", score AS \"score?: f64\", \
                mariner_score AS \"mariner_score?: f64\", \
                mariner_popularity AS \"mariner_popularity?: f64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
             FROM tv_shows WHERE title_key = ?1 AND library_id = ?2",
        title_key,
        library_id
    )
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Load shows by id in no particular order; empty `ids` skips the query. Used by
/// the search service to hydrate the union-ordered id list.
pub async fn find_by_ids(pool: &SqlitePool, ids: &[ShowId]) -> Result<Vec<TvShow>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, \
             created_at, updated_at \
             FROM tv_shows WHERE id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<TvShow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn count(pool: &SqlitePool) -> Result<i64, ModelError> {
    sqlx::query_scalar!("SELECT COUNT(*) AS \"count!: i64\" FROM tv_shows")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The subset of `ids` that are presentable (show-level metadata, or at least one
/// presentable episode) — used to filter a listing whose query is shared with
/// non-listing callers.
pub async fn presentable_show_ids(
    pool: &SqlitePool,
    ids: &[ShowId],
) -> Result<std::collections::HashSet<ShowId>, ModelError> {
    if ids.is_empty() {
        return Ok(std::collections::HashSet::new());
    }
    let mut builder =
        sqlx::QueryBuilder::<sqlx::Sqlite>::new("SELECT ts.id FROM tv_shows ts WHERE ts.id IN (");
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");
    push_metadata_present_show(&mut builder);
    let rows: Vec<(ShowId,)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// Whether any present episode is flagged `needs_review` — drives the
/// best-effort-match badge on the show-detail page.
pub async fn needs_review(pool: &SqlitePool, show_id: ShowId) -> Result<bool, ModelError> {
    let exists: i64 = sqlx::query_scalar!(
        "SELECT EXISTS (\
           SELECT 1 FROM tv_seasons tvs \
           JOIN media_items mi ON mi.season_id = tvs.id \
           JOIN media_metadata mm ON mm.media_item_id = mi.id \
           WHERE tvs.show_id = ?1 AND mi.missing_since IS NULL AND mm.needs_review = 1\
         ) AS \"exists!: i64\"",
        show_id
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(exists != 0)
}

/// Count shows matching a search query — the show's own title or any episode's
/// title/cast/crew. Its WHERE clause must stay identical to the shows branch of
/// `media_item::search_matches`, which drives that list's pagination, including
/// the `ts.content_rating` restriction.
pub async fn count_search_shows(
    pool: &SqlitePool,
    query: &str,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let Some(match_query) = crate::models::media_item::fts_query(query) else {
        return Ok(0);
    };
    let normalized_query = mariner_types::normalize_name(query);
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT COUNT(*) FROM tv_shows ts WHERE ((ts.id IN \
             (SELECT entity_id FROM search_index WHERE entity_type = 'show' AND search_index MATCH ",
    );
    builder.push_bind(match_query);
    builder.push(
        ")) OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_metadata mm ON mm.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND mm.title LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_cast mic ON mic.media_item_id = mi.id \
              JOIN people p ON p.id = mic.person_id \
              WHERE tvs.show_id = ts.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_crew micr ON micr.media_item_id = mi.id \
              JOIN people p ON p.id = micr.person_id \
              WHERE tvs.show_id = ts.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM alternate_titles at \
              WHERE at.entity_type = 'show' AND at.entity_id = ts.id \
                AND instr(at.normalized_title, ",
    );
    builder.push_bind(normalized_query.clone());
    builder.push(
        ") > 0) OR EXISTS (SELECT 1 FROM metadata_translations mt \
              WHERE mt.entity_type = 'show' AND mt.entity_id = ts.id \
                AND mt.field IN ('title', 'overview') AND instr(mt.normalized_value, ",
    );
    builder.push_bind(normalized_query.clone());
    builder.push(") > 0))");
    push_show_library_filter(&mut builder, allowed);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    push_metadata_present_show(&mut builder);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Shows in a library whose metadata is incomplete: no poster, a season with a
/// NULL name (new since the last enrich), or a present episode with no metadata
/// row / a bare fallback.
pub async fn find_shows_needing_enrichment(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as!(
        TvShow,
        "SELECT DISTINCT s.id AS \"id!: ShowId\", s.library_id AS \"library_id!: LibraryId\", \
                s.title AS \"title!: String\", s.provider_id AS \"provider_id?: String\", \
                s.provider AS \"provider?: String\", s.poster_url AS \"poster_url?: String\", \
                s.backdrop_url AS \"backdrop_url?: String\", s.overview AS \"overview?: String\", \
                s.year AS \"year?: i64\", s.content_rating AS \"content_rating?: String\", \
                s.status AS \"status?: String\", \
                s.original_language AS \"original_language?: String\", \
                s.original_country AS \"original_country?: String\", \
                s.original_network AS \"original_network?: String\", \
                s.first_aired AS \"first_aired?: i64\", s.last_aired AS \"last_aired?: i64\", \
                s.next_aired AS \"next_aired?: i64\", \
                s.average_runtime AS \"average_runtime?: i64\", s.score AS \"score?: f64\", \
                s.mariner_score AS \"mariner_score?: f64\", \
                s.mariner_popularity AS \"mariner_popularity?: f64\", \
                s.created_at AS \"created_at!: i64\", s.updated_at AS \"updated_at!: i64\" \
             FROM tv_shows s \
             WHERE s.library_id = ?1 \
               AND (s.poster_url IS NULL \
                    OR EXISTS (SELECT 1 FROM tv_seasons \
                               WHERE show_id = s.id AND name IS NULL) \
                    OR EXISTS (SELECT 1 FROM tv_seasons ts2 \
                               JOIN media_items mi2 ON mi2.season_id = ts2.id \
                               LEFT JOIN media_metadata mm2 ON mm2.media_item_id = mi2.id \
                               WHERE ts2.show_id = s.id \
                                 AND mi2.library_id = s.library_id \
                                 AND mi2.missing_since IS NULL \
                                 AND (mm2.media_item_id IS NULL \
                                      OR mm2.provider = 'fallback')))",
        library_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Shows needing enrichment that have genuinely new work since `since` (a scan
/// start). The bound is deliberately split per table: adding a season inserts a
/// `tv_seasons` row without touching `tv_shows.updated_at`, so a single
/// show-level bound would miss exactly the new-season case this exists for.
///
/// Permanent poster failures are not replayed on unchanged rescans; new seasons
/// on existing shows are.
pub async fn find_shows_needing_enrichment_since(
    pool: &SqlitePool,
    library_id: LibraryId,
    since: i64,
) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as!(
        TvShow,
        "SELECT DISTINCT s.id AS \"id!: ShowId\", s.library_id AS \"library_id!: LibraryId\", \
                s.title AS \"title!: String\", s.provider_id AS \"provider_id?: String\", \
                s.provider AS \"provider?: String\", s.poster_url AS \"poster_url?: String\", \
                s.backdrop_url AS \"backdrop_url?: String\", s.overview AS \"overview?: String\", \
                s.year AS \"year?: i64\", s.content_rating AS \"content_rating?: String\", \
                s.status AS \"status?: String\", \
                s.original_language AS \"original_language?: String\", \
                s.original_country AS \"original_country?: String\", \
                s.original_network AS \"original_network?: String\", \
                s.first_aired AS \"first_aired?: i64\", s.last_aired AS \"last_aired?: i64\", \
                s.next_aired AS \"next_aired?: i64\", \
                s.average_runtime AS \"average_runtime?: i64\", s.score AS \"score?: f64\", \
                s.mariner_score AS \"mariner_score?: f64\", \
                s.mariner_popularity AS \"mariner_popularity?: f64\", \
                s.created_at AS \"created_at!: i64\", s.updated_at AS \"updated_at!: i64\" \
             FROM tv_shows s \
             WHERE s.library_id = ?1 \
               AND (\
                    (s.poster_url IS NULL AND s.updated_at >= ?2) \
                    OR EXISTS (SELECT 1 FROM tv_seasons ts \
                               WHERE ts.show_id = s.id \
                                 AND ts.name IS NULL \
                                 AND ts.updated_at >= ?2) \
                    OR EXISTS (SELECT 1 FROM tv_seasons ts2 \
                               JOIN media_items mi2 ON mi2.season_id = ts2.id \
                               LEFT JOIN media_metadata mm2 ON mm2.media_item_id = mi2.id \
                               WHERE ts2.show_id = s.id \
                                 AND mi2.library_id = s.library_id \
                                 AND mi2.missing_since IS NULL \
                                 AND (mm2.media_item_id IS NULL \
                                      OR mm2.provider = 'fallback') \
                                 AND (mi2.created_at >= ?2 OR mi2.updated_at >= ?2)) \
               )",
        library_id,
        since
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a show by id. Returns `DatabaseError` if a foreign key blocks it (e.g.
/// the show still has seasons — `ON DELETE RESTRICT`).
// Used by the mariner crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: ShowId) -> Result<(), ModelError> {
    // `tv_show_trailers.show_id` is FK-RESTRICT, so clear trailers before removing
    // the show (mirrors the media-item trailer cleanup).
    write_actor
        .delete(
            WritePriority::High,
            TableName::TvShowTrailers,
            vec!["show_id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    write_actor
        .delete(
            WritePriority::High,
            TableName::TvShows,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    crate::models::provider_id::delete_for_entity(
        write_actor,
        crate::models::provider_id::ProviderIdEntity::Show,
        &crate::models::provider_id::show_ref(&id),
    )
    .await?;
    crate::models::provider_score::delete_for_entity(
        write_actor,
        crate::models::provider_score::ScoreEntity::Show,
        &crate::models::provider_id::show_ref(&id),
    )
    .await?;
    crate::models::metadata_refresh_state::delete_for_entity(
        write_actor,
        crate::models::metadata_refresh_state::RefreshEntityType::Show,
        &crate::models::metadata_refresh_state::show_ref(&id),
    )
    .await?;
    Ok(())
}

pub(crate) fn push_unmatched_shows(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>) {
    qb.push(
        " FROM tv_shows ts JOIN libraries l ON l.id = ts.library_id \
             WHERE l.type = 'tv' AND ",
    )
    .push(crate::models::media_item::UNMATCHED_SHOW);
    push_metadata_present_show(qb);
}

pub async fn unmatched_shows(pool: &SqlitePool) -> Result<(i64, Vec<ShowHealthItem>), ModelError> {
    let mut qb = sqlx::QueryBuilder::new("SELECT COUNT(*) OVER () AS total, ts.id, ts.title");
    push_unmatched_shows(&mut qb);
    qb.push(" ORDER BY ts.updated_at DESC, ts.id LIMIT 50");
    crate::models::media_item::health_sample(pool, qb).await
}

/// Every show's id + title — the extras roll-up's folder→show matcher, so a large
/// show table costs one cheap scan.
pub async fn find_title_map(pool: &SqlitePool) -> Result<Vec<(ShowId, String)>, ModelError> {
    struct TitleMapRow {
        id: ShowId,
        title: String,
    }
    let rows = sqlx::query_as!(
        TitleMapRow,
        "SELECT id AS \"id!: ShowId\", title AS \"title!: String\" \
         FROM tv_shows ORDER BY title"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|row| (row.id, row.title)).collect())
}

/// Remaining metadata gaps for ONE show — what the metadata-apply endpoint reports
/// after a manual apply, so the admin learns what the show still needs instead of
/// a bare 204. Same predicates as the missing-metadata health bucket.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShowMetadataGaps {
    pub missing_poster: bool,
    /// Present episodes still without real metadata.
    pub incomplete_episodes: i64,
    /// Those episodes' paths (capped by the caller's `path_limit`) — the actionable
    /// list the admin resolves next.
    pub incomplete_episode_paths: Vec<String>,
}

/// Compute [`ShowMetadataGaps`] for one show; returns zeroed gaps when the show
/// does not exist.
pub async fn show_metadata_gaps(
    pool: &SqlitePool,
    show_id: &ShowId,
    path_limit: i64,
) -> Result<ShowMetadataGaps, ModelError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    show_metadata_gaps_on(&mut conn, show_id, path_limit).await
}

pub const APPLY_GAPS_PATH_LIMIT: i64 = 20;

pub(crate) async fn show_metadata_gaps_on(
    conn: &mut sqlx::SqliteConnection,
    show_id: &ShowId,
    path_limit: i64,
) -> Result<ShowMetadataGaps, ModelError> {
    struct ShowGapCounts {
        poster_missing: i64,
        incomplete: i64,
    }
    let counts = sqlx::query_as!(
        ShowGapCounts,
        "SELECT COALESCE((SELECT (s.poster_url IS NULL) FROM tv_shows s WHERE s.id = ?1), 0) AS \"poster_missing!: i64\", \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = ?1 \
                    AND mi.missing_since IS NULL \
                    AND (mm.media_item_id IS NULL \
                         OR mm.provider = 'fallback' \
                         OR mm.needs_review = 1)) AS \"incomplete!: i64\"",
        show_id
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let paths: Vec<String> = sqlx::query_scalar!(
        "SELECT mi.path AS \"path!: String\" FROM tv_seasons tvs \
           JOIN media_items mi ON mi.season_id = tvs.id \
           LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
          WHERE tvs.show_id = ?1 \
            AND mi.missing_since IS NULL \
            AND (mm.media_item_id IS NULL \
                 OR mm.provider = 'fallback' \
                 OR mm.needs_review = 1) \
          ORDER BY mi.path LIMIT ?2",
        show_id,
        path_limit
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(ShowMetadataGaps {
        missing_poster: counts.poster_missing != 0,
        incomplete_episodes: counts.incomplete,
        incomplete_episode_paths: paths,
    })
}
