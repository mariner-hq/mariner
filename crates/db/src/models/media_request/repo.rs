//! Media-request repository — typed database access for `media_requests`.
//!
//! Reads use the pool; writes go through the serial WriteActor. The admin
//! list is one indexed query: requester identity plus an optional
//! `provider_ids` match for the “already in library” link.

use super::model::{
    AdminMediaRequest, MediaRequest, NewMediaRequest, RequestMediaType, RequestSource,
    RequestStatus,
};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{MediaRequestId, UserId};
use sqlx::{FromRow, SqlitePool};
use tokio::sync::oneshot;

/// Insert a new pending request and return the constructed row.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewMediaRequest,
) -> Result<MediaRequest, ModelError> {
    let id = MediaRequestId::new();
    // Build the domain row from the discriminated input first; the insert
    // values and the returned row then cannot drift apart.
    let request = match new {
        NewMediaRequest::Provider {
            requested_by,
            snapshot,
            note,
            created_at,
            updated_at,
        } => MediaRequest {
            id: id.clone(),
            requested_by: requested_by.clone(),
            source: RequestSource::Provider,
            provider: Some(snapshot.provider.clone()),
            provider_id: Some(snapshot.provider_id.clone()),
            media_type: Some(snapshot.media_type),
            title: snapshot.title.clone(),
            description: None,
            overview: snapshot.overview.clone(),
            year: snapshot.year,
            poster_url: snapshot.poster_url.clone(),
            runtime_minutes: snapshot.runtime_minutes,
            release_date: snapshot.release_date.clone(),
            content_rating: snapshot.content_rating.clone(),
            vote_average: snapshot.vote_average,
            vote_count: snapshot.vote_count,
            note: note.clone(),
            status: RequestStatus::Pending,
            resolved_by: None,
            resolved_at: None,
            created_at: *created_at,
            updated_at: *updated_at,
        },
        NewMediaRequest::Manual {
            requested_by,
            title,
            description,
            created_at,
            updated_at,
        } => MediaRequest {
            id: id.clone(),
            requested_by: requested_by.clone(),
            source: RequestSource::Manual,
            provider: None,
            provider_id: None,
            media_type: None,
            title: title.clone(),
            description: description.clone(),
            overview: None,
            year: None,
            poster_url: None,
            runtime_minutes: None,
            release_date: None,
            content_rating: None,
            vote_average: None,
            vote_count: None,
            note: None,
            status: RequestStatus::Pending,
            resolved_by: None,
            resolved_at: None,
            created_at: *created_at,
            updated_at: *updated_at,
        },
    };

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::MediaRequests,
            columns: vec![
                "id",
                "requested_by",
                "source",
                "provider",
                "provider_id",
                "media_type",
                "title",
                "description",
                "overview",
                "year",
                "poster_url",
                "runtime_minutes",
                "release_date",
                "content_rating",
                "vote_average",
                "vote_count",
                "note",
                "status",
                "resolved_by",
                "resolved_at",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(request.id.to_string()),
                SqlValue::text(request.requested_by.to_string()),
                SqlValue::text(request.source.as_str()),
                SqlValue::opt_text(request.provider.as_deref()),
                SqlValue::opt_text(request.provider_id.as_deref()),
                SqlValue::opt_text(request.media_type.map(|media_type| media_type.as_str())),
                SqlValue::text(request.title.as_str()),
                SqlValue::opt_text(request.description.as_deref()),
                SqlValue::opt_text(request.overview.as_deref()),
                SqlValue::opt_integer(request.year),
                SqlValue::opt_text(request.poster_url.as_deref()),
                SqlValue::opt_integer(request.runtime_minutes),
                SqlValue::opt_text(request.release_date.as_deref()),
                SqlValue::opt_text(request.content_rating.as_deref()),
                request
                    .vote_average
                    .map(SqlValue::real)
                    .unwrap_or_else(SqlValue::null),
                SqlValue::opt_integer(request.vote_count),
                SqlValue::opt_text(request.note.as_deref()),
                SqlValue::text(request.status.as_str()),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(request.created_at),
                SqlValue::integer(request.updated_at),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(request)
}

/// Find one request by id. Missing rows are `MediaRequestNotFound`.
pub async fn find_by_id(pool: &SqlitePool, id: MediaRequestId) -> Result<MediaRequest, ModelError> {
    sqlx::query_as::<_, MediaRequestRow>(
        "SELECT id, requested_by, source, provider, provider_id, media_type, \
                title, description, overview, year, poster_url, runtime_minutes, release_date, \
                content_rating, vote_average, vote_count, note, status, resolved_by, resolved_at, \
                created_at, updated_at \
         FROM media_requests WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .map(MediaRequestRow::into_request)
    .ok_or_else(|| ModelError::MediaRequestNotFound(id.to_string()))
}

/// List one user's requests, newest first.
pub async fn list_by_requester(
    pool: &SqlitePool,
    requested_by: UserId,
    offset: i64,
    limit: i64,
) -> Result<Vec<MediaRequest>, ModelError> {
    sqlx::query_as::<_, MediaRequestRow>(
        "SELECT id, requested_by, source, provider, provider_id, media_type, \
                title, description, overview, year, poster_url, runtime_minutes, release_date, \
                content_rating, vote_average, vote_count, note, status, resolved_by, resolved_at, \
                created_at, updated_at \
         FROM media_requests WHERE requested_by = ?1 \
         ORDER BY created_at DESC, id DESC LIMIT ?2 OFFSET ?3",
    )
    .bind(requested_by)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|rows| {
        rows.into_iter()
            .map(MediaRequestRow::into_request)
            .collect()
    })
}

/// Count one user's requests.
pub async fn count_by_requester(
    pool: &SqlitePool,
    requested_by: UserId,
) -> Result<i64, ModelError> {
    let (count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM media_requests WHERE requested_by = ?1")
            .bind(requested_by)
            .fetch_one(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(count)
}

/// Count every pending request — the admin rail badge and inbox subline.
pub async fn count_pending(pool: &SqlitePool) -> Result<i64, ModelError> {
    let (count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM media_requests WHERE status = 'pending'")
            .fetch_one(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(count)
}

/// The admin inbox: requester identity plus an optional existing-library
/// entity for provider requests.
///
/// The filtered and unfiltered statements are separate on purpose: a
/// `(?1 IS NULL OR status = ?1)` predicate makes SQLite plan generically and
/// scan the whole table instead of seeking `idx_media_requests_status`.
macro_rules! admin_list_sql {
    ($tail:literal) => {
        concat!(
            "SELECT r.*, u.username, p.display_name AS profile_display_name, ",
            "u.display_name AS account_display_name, pi.entity_id AS existing_entity_id ",
            "FROM media_requests r JOIN users u ON u.id = r.requested_by ",
            "LEFT JOIN profiles p ON p.user_id = u.id ",
            "LEFT JOIN provider_ids pi ON r.source = 'provider' ",
            "AND pi.entity_type = CASE r.media_type WHEN 'movie' THEN 'movie' ELSE 'show' END ",
            "AND pi.provider = r.provider AND pi.provider_key = r.provider_id",
            $tail
        )
    };
}

const ADMIN_LIST_FILTERED: &str = admin_list_sql!(
    " WHERE r.status = ?1 ORDER BY r.created_at DESC, r.id DESC LIMIT ?2 OFFSET ?3"
);
const ADMIN_LIST_ALL: &str =
    admin_list_sql!(" ORDER BY r.created_at DESC, r.id DESC LIMIT ?1 OFFSET ?2");

pub async fn list_admin(
    pool: &SqlitePool,
    status: Option<RequestStatus>,
    offset: i64,
    limit: i64,
) -> Result<Vec<AdminMediaRequest>, ModelError> {
    let rows = match status {
        Some(status) => {
            sqlx::query_as::<_, AdminMediaRequestRow>(ADMIN_LIST_FILTERED)
                .bind(status.as_str())
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await
        }
        None => {
            sqlx::query_as::<_, AdminMediaRequestRow>(ADMIN_LIST_ALL)
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await
        }
    }
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(AdminMediaRequestRow::into_admin)
        .collect())
}

/// Count the admin inbox for a status filter (`None` = all).
///
/// Same split as [`list_admin`]: the status predicate must be static so the
/// planner can seek the status index.
pub async fn count_admin(
    pool: &SqlitePool,
    status: Option<RequestStatus>,
) -> Result<i64, ModelError> {
    let (count,): (i64,) = match status {
        Some(status) => {
            sqlx::query_as("SELECT COUNT(*) FROM media_requests WHERE status = ?1")
                .bind(status.as_str())
                .fetch_one(pool)
                .await
        }
        None => {
            sqlx::query_as("SELECT COUNT(*) FROM media_requests")
                .fetch_one(pool)
                .await
        }
    }
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(count)
}

/// Move a pending request to a terminal status. The conditional filter makes
/// concurrent admin actions safe: zero rows means someone already resolved it.
pub async fn resolve(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: MediaRequestId,
    status: RequestStatus,
    resolved_by: UserId,
    now: i64,
) -> Result<MediaRequest, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::MediaRequests,
            set_columns: vec!["status", "resolved_by", "resolved_at", "updated_at"],
            set_values: vec![
                SqlValue::text(status.as_str()),
                SqlValue::text(resolved_by.to_string()),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            filter_columns: vec!["id", "status"],
            filter_values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(RequestStatus::Pending.as_str()),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    if rows == 0 {
        return Err(ModelError::MediaRequestNotPending(id.to_string()));
    }
    find_by_id(pool, id).await
}

/// Delete a pending request (the requester's withdrawal). Returns the number
/// of rows removed; zero means it was already resolved.
pub async fn delete_pending(
    write_actor: &WriteActorHandle,
    id: MediaRequestId,
) -> Result<u64, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::MediaRequests,
            filter_columns: vec!["id", "status"],
            filter_values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(RequestStatus::Pending.as_str()),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

#[derive(Debug, FromRow)]
struct MediaRequestRow {
    id: MediaRequestId,
    requested_by: UserId,
    source: RequestSource,
    provider: Option<String>,
    provider_id: Option<String>,
    media_type: Option<RequestMediaType>,
    title: String,
    description: Option<String>,
    overview: Option<String>,
    year: Option<i64>,
    poster_url: Option<String>,
    runtime_minutes: Option<i64>,
    release_date: Option<String>,
    content_rating: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<i64>,
    note: Option<String>,
    status: RequestStatus,
    resolved_by: Option<UserId>,
    resolved_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

impl MediaRequestRow {
    fn into_request(self) -> MediaRequest {
        MediaRequest {
            id: self.id,
            requested_by: self.requested_by,
            source: self.source,
            provider: self.provider,
            provider_id: self.provider_id,
            media_type: self.media_type,
            title: self.title,
            description: self.description,
            overview: self.overview,
            year: self.year,
            poster_url: self.poster_url,
            runtime_minutes: self.runtime_minutes,
            release_date: self.release_date,
            content_rating: self.content_rating,
            vote_average: self.vote_average,
            vote_count: self.vote_count,
            note: self.note,
            status: self.status,
            resolved_by: self.resolved_by,
            resolved_at: self.resolved_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(Debug, FromRow)]
struct AdminMediaRequestRow {
    id: MediaRequestId,
    requested_by: UserId,
    source: RequestSource,
    provider: Option<String>,
    provider_id: Option<String>,
    media_type: Option<RequestMediaType>,
    title: String,
    description: Option<String>,
    overview: Option<String>,
    year: Option<i64>,
    poster_url: Option<String>,
    runtime_minutes: Option<i64>,
    release_date: Option<String>,
    content_rating: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<i64>,
    note: Option<String>,
    status: RequestStatus,
    resolved_by: Option<UserId>,
    resolved_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
    username: String,
    profile_display_name: Option<String>,
    account_display_name: Option<String>,
    existing_entity_id: Option<String>,
}

impl AdminMediaRequestRow {
    fn into_admin(self) -> AdminMediaRequest {
        let requester_display_name = self.profile_display_name.or(self.account_display_name);
        AdminMediaRequest {
            request: MediaRequest {
                id: self.id,
                requested_by: self.requested_by,
                source: self.source,
                provider: self.provider,
                provider_id: self.provider_id,
                media_type: self.media_type,
                title: self.title,
                description: self.description,
                overview: self.overview,
                year: self.year,
                poster_url: self.poster_url,
                runtime_minutes: self.runtime_minutes,
                release_date: self.release_date,
                content_rating: self.content_rating,
                vote_average: self.vote_average,
                vote_count: self.vote_count,
                note: self.note,
                status: self.status,
                resolved_by: self.resolved_by,
                resolved_at: self.resolved_at,
                created_at: self.created_at,
                updated_at: self.updated_at,
            },
            requester_username: self.username,
            requester_display_name,
            existing_entity_id: self.existing_entity_id,
        }
    }
}
