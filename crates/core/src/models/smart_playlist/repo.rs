//! Repository functions for smart playlists (MAR-026).
//!
//! Evaluation is a single parameterized SQL query built with `QueryBuilder` —
//! every value is a bound parameter, never string-interpolated (no injection
//! surface). Clauses combine with AND at the WHERE level; genre and watched
//! rules use `EXISTS` subqueries so a row is never duplicated (an item tagged
//! with two matching genres still appears once).

use super::model::{
    ComparisonOperator, EqualityOperator, GenreOperator, NewSmartPlaylist, SmartPlaylist,
    SmartPlaylistRule, SmartPlaylistSort,
};
use crate::domain::{SmartPlaylistId, UserId};
use crate::models::error::ModelError;
use crate::models::media_metadata::push_content_rating_filter;
use crate::models::MediaItem;
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::types::Json;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::oneshot;

/// The exact media-item column list, matching the [`MediaItem`] struct shape.
const ITEM_COLUMNS: &str = "mi.id, mi.library_id, mi.path, mi.size, mi.mtime, mi.missing_since, \
                            mi.season_id, mi.episode_number, mi.album_id, mi.track_number, \
                            mi.created_at, mi.updated_at";

/// Rule filter shared by the matching-items query and its count twin.
#[derive(Debug, Clone)]
pub struct SmartPlaylistFilter<'a> {
    /// Typed rules, AND-combined. Empty = match every item.
    pub rules: &'a [SmartPlaylistRule],
    /// The playlist owner — watched-state rules are scoped to this user.
    pub owner_user_id: UserId,
    /// Reference "now" (unix seconds) for sliding added-within-days windows.
    /// Caller-supplied so tests control time (same convention as MAR-025).
    pub now: i64,
}

/// Parameters for the paginated matching-items query (ADR-020).
#[derive(Debug, Clone)]
pub struct EvaluateSmartPlaylistParams<'a> {
    pub filter: SmartPlaylistFilter<'a>,
    pub sort: SmartPlaylistSort,
    pub offset: i64,
    pub limit: i64,
}

// ---------------------------------------------------------------------------
// CRUD
// ---------------------------------------------------------------------------

/// Insert a new smart playlist and return the full row.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewSmartPlaylist,
) -> Result<SmartPlaylist, ModelError> {
    let id = SmartPlaylistId::new();

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::SmartPlaylists,
            columns: vec![
                "id",
                "owner_user_id",
                "name",
                "rules",
                "sort_order",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.owner_user_id().to_string()),
                SqlValue::text(new.name()),
                SqlValue::text(new.rules().0.to_string()),
                SqlValue::opt_text(new.sort_order()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(SmartPlaylist {
        id,
        owner_user_id: new.owner_user_id(),
        name: new.name().to_owned(),
        rules: new.rules().clone(),
        sort_order: new.sort_order().map(str::to_owned),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

/// Find a smart playlist by its id.
pub async fn find_by_id(
    pool: &SqlitePool,
    id: SmartPlaylistId,
) -> Result<SmartPlaylist, ModelError> {
    sqlx::query_as::<_, SmartPlaylist>(
        "SELECT id, owner_user_id, name, rules, sort_order, created_at, updated_at \
             FROM smart_playlists WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::SmartPlaylistNotFound(id.to_string()))
}

/// Find all smart playlists owned by a user, newest first.
///
/// Playlists created within the same second are ordered by their (arbitrary)
/// UUID — the relative order of same-second creations is unspecified.
pub async fn find_by_owner_id(
    pool: &SqlitePool,
    owner_user_id: UserId,
) -> Result<Vec<SmartPlaylist>, ModelError> {
    sqlx::query_as::<_, SmartPlaylist>(
        "SELECT id, owner_user_id, name, rules, sort_order, created_at, updated_at \
             FROM smart_playlists WHERE owner_user_id = ?1 \
             ORDER BY created_at DESC, id DESC",
    )
    .bind(owner_user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Replace a playlist's name, rules, and sort order in place (full replace —
/// the PUT semantics of the API layer).
pub async fn update(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: SmartPlaylistId,
    name: &str,
    rules: &Json<serde_json::Value>,
    sort_order: Option<&str>,
    updated_at: i64,
) -> Result<SmartPlaylist, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::SmartPlaylists,
            set_columns: vec!["name", "rules", "sort_order", "updated_at"],
            set_values: vec![
                SqlValue::text(name),
                SqlValue::text(rules.0.to_string()),
                SqlValue::opt_text(sort_order),
                SqlValue::integer(updated_at),
            ],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::SmartPlaylistNotFound(id.to_string()));
    }

    // Read back the updated row — the actor returns rows_affected, not the row.
    find_by_id(pool, id).await
}

/// Delete a smart playlist. Returns `SmartPlaylistNotFound` if it does not exist.
pub async fn delete(write_actor: &WriteActorHandle, id: SmartPlaylistId) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::SmartPlaylists,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::SmartPlaylistNotFound(id.to_string()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Evaluation — read-time, never materialized
// ---------------------------------------------------------------------------

/// Run the saved query: media items matching all rules, sorted and paginated.
/// `restriction` (MAR-034) optionally filters by content rating.
pub async fn find_matching_items(
    pool: &SqlitePool,
    params: &EvaluateSmartPlaylistParams<'_>,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT ");
    builder.push(ITEM_COLUMNS);
    builder.push(
        " FROM media_items mi \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                   JOIN libraries l ON l.id = mi.library_id ",
    );
    push_where(&mut builder, &params.filter, restriction);
    builder.push(" ORDER BY ");
    push_sort(&mut builder, params.sort);
    builder.push(" LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count media items matching all rules (mirrors [`find_matching_items`]'s
/// filters exactly, minus ordering and pagination).
pub async fn count_matching_items(
    pool: &SqlitePool,
    filter: &SmartPlaylistFilter<'_>,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id ",
    );
    push_where(&mut builder, filter, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Append `WHERE 1=1` plus one AND-combined clause per rule, then the
/// MAR-034 content-rating predicate when a restriction is present.
fn push_where(
    builder: &mut QueryBuilder<Sqlite>,
    filter: &SmartPlaylistFilter<'_>,
    restriction: Option<&ContentRestriction>,
) {
    builder.push("WHERE 1=1");
    for rule in filter.rules {
        match rule {
            SmartPlaylistRule::Genre { operator, value } => {
                let negate = matches!(operator, GenreOperator::NotIn);
                builder.push(" AND ");
                if negate {
                    builder.push("NOT ");
                }
                // EXISTS keeps rows distinct when an item has several matching
                // genres (a JOIN would duplicate).
                builder.push(
                    "EXISTS (SELECT 1 FROM media_item_genres mig \
                               JOIN genres g ON g.id = mig.genre_id \
                              WHERE mig.media_item_id = mi.id AND g.name IN (",
                );
                let mut sep = builder.separated(", ");
                for name in value {
                    sep.push_bind(name);
                }
                builder.push("))");
            }
            SmartPlaylistRule::Year { operator, value } => {
                builder.push(" AND mm.year ");
                push_comparison(builder, *operator);
                builder.push_bind(value);
            }
            SmartPlaylistRule::Rating { operator, value } => {
                builder.push(" AND mm.vote_average ");
                push_comparison(builder, *operator);
                builder.push_bind(value);
            }
            SmartPlaylistRule::AddedWithinDays { value } => {
                // Sliding window: created within the last N days of `now`.
                builder.push(" AND mi.created_at >= ");
                builder.push_bind(filter.now);
                builder.push(" - ");
                builder.push_bind(value * 86_400);
            }
            SmartPlaylistRule::Watched { value } => {
                builder.push(" AND ");
                if !value {
                    builder.push("NOT ");
                }
                // Scoped to the playlist owner (MAR-025: completed = 1).
                builder.push(
                    "EXISTS (SELECT 1 FROM playback_state ps \
                              WHERE ps.media_item_id = mi.id AND ps.user_id = ",
                );
                builder.push_bind(&filter.owner_user_id);
                builder.push(" AND ps.completed = 1)");
            }
            SmartPlaylistRule::LibraryType { operator, value } => {
                builder.push(" AND l.type ");
                match operator {
                    EqualityOperator::Eq => builder.push("= "),
                    EqualityOperator::NotEq => builder.push("!= "),
                };
                builder.push_bind(value);
            }
            SmartPlaylistRule::Title { value } => {
                // Same LIKE-substring convention as MAR-015's search.
                builder.push(" AND mm.title LIKE '%' || ");
                builder.push_bind(value);
                builder.push(" || '%'");
            }
        }
    }
    push_content_rating_filter(builder, restriction);
}

fn push_comparison(builder: &mut QueryBuilder<Sqlite>, op: ComparisonOperator) {
    match op {
        ComparisonOperator::Eq => builder.push("= "),
        ComparisonOperator::Gt => builder.push("> "),
        ComparisonOperator::Gte => builder.push(">= "),
        ComparisonOperator::Lt => builder.push("< "),
        ComparisonOperator::Lte => builder.push("<= "),
    };
}

fn push_sort(builder: &mut QueryBuilder<Sqlite>, sort: SmartPlaylistSort) {
    // NULLS FIRST/LAST needs SQLite >= 3.30; the bundled version is 3.51.3.
    // NULLs (missing year/rating) sort last on DESC and first on ASC.
    match sort {
        SmartPlaylistSort::AddedDesc => {
            builder.push("mi.created_at DESC, mi.id DESC");
        }
        SmartPlaylistSort::AddedAsc => {
            builder.push("mi.created_at ASC, mi.id ASC");
        }
        SmartPlaylistSort::RatingDesc => {
            builder.push("mm.vote_average DESC NULLS LAST, mi.id DESC");
        }
        SmartPlaylistSort::RatingAsc => {
            builder.push("mm.vote_average ASC NULLS FIRST, mi.id ASC");
        }
        SmartPlaylistSort::YearDesc => {
            builder.push("mm.year DESC NULLS LAST, mi.id DESC");
        }
        SmartPlaylistSort::YearAsc => {
            builder.push("mm.year ASC NULLS FIRST, mi.id ASC");
        }
        SmartPlaylistSort::TitleAsc => {
            builder.push("mm.title ASC, mi.id ASC");
        }
    };
}
