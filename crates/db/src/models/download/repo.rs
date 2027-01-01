//! Download repository — typed access to `downloads`.
//!
//! Execution state lives on the linked `jobs` row; this table owns the artifact,
//! its rendition, and the admission reservation for unfinished work.

use super::model::{Download, DownloadWithUser, NewDownload};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{DeviceId, DownloadId, ItemId, JobId, JobStatus, SubtitleId, UserId, WaitingReason};
use sqlx::{Sqlite, SqlitePool};

const DOWNLOAD_COLUMNS: &str = "id, user_id, media_item_id, job_id, device_id, device_label, \
     requested_session_id, tier_name, width, height, video_bitrate_kbps, container, video_codec, \
     audio_codec, subtitle_track_id, hdr, delivered_mode, rendition_hash, file_path, file_size, \
     estimated_bytes, created_at, ready_at, expires_at";

fn text(value: impl ToString) -> SqlValue {
    SqlValue::text(value.to_string())
}

fn opt_text(value: Option<&str>) -> SqlValue {
    value.map_or(SqlValue::null(), SqlValue::text)
}

/// Insert a prepared-copy row. `file_path`/`file_size`/`ready_at` start empty.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewDownload,
) -> Result<Download, ModelError> {
    write_actor
        .insert(
            WritePriority::High,
            TableName::Downloads,
            vec![
                "id",
                "user_id",
                "media_item_id",
                "job_id",
                "device_id",
                "device_label",
                "requested_session_id",
                "tier_name",
                "width",
                "height",
                "video_bitrate_kbps",
                "container",
                "video_codec",
                "audio_codec",
                "subtitle_track_id",
                "hdr",
                "delivered_mode",
                "rendition_hash",
                "estimated_bytes",
                "created_at",
                "expires_at",
            ],
            vec![
                text(&new.id),
                text(&new.user_id),
                text(&new.media_item_id),
                opt_text(new.job_id.as_ref().map(|id| id.as_str())),
                opt_text(new.device_id.as_ref().map(|id| id.as_str())),
                opt_text(new.device_label.as_deref()),
                opt_text(new.requested_session_id.as_deref()),
                text(&new.tier_name),
                SqlValue::integer(new.width),
                SqlValue::integer(new.height),
                SqlValue::integer(new.video_bitrate_kbps),
                text(&new.container),
                text(&new.video_codec),
                text(&new.audio_codec),
                opt_text(
                    new.subtitle_track_id
                        .as_ref()
                        .map(crate::SubtitleId::as_str),
                ),
                SqlValue::integer(i64::from(new.hdr)),
                text(&new.delivered_mode),
                text(&new.rendition_hash),
                SqlValue::integer(new.estimated_bytes),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.expires_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(Download {
        id: new.id.clone(),
        user_id: new.user_id.clone(),
        media_item_id: new.media_item_id.clone(),
        job_id: new.job_id.clone(),
        device_id: new.device_id.clone(),
        device_label: new.device_label.clone(),
        requested_session_id: new.requested_session_id.clone(),
        tier_name: new.tier_name.clone(),
        width: new.width,
        height: new.height,
        video_bitrate_kbps: new.video_bitrate_kbps,
        container: new.container.clone(),
        video_codec: new.video_codec.clone(),
        audio_codec: new.audio_codec.clone(),
        subtitle_track_id: new.subtitle_track_id.clone(),
        hdr: new.hdr,
        delivered_mode: new.delivered_mode.clone(),
        rendition_hash: new.rendition_hash.clone(),
        file_path: None,
        file_size: None,
        estimated_bytes: new.estimated_bytes,
        created_at: new.created_at,
        ready_at: None,
        expires_at: new.expires_at,
    })
}

pub async fn find_by_id(pool: &SqlitePool, id: DownloadId) -> Result<Download, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE id = ");
    query.push_bind(id.to_string());
    query
        .build_query_as::<Download>()
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?
        .ok_or(ModelError::DownloadNotFound(id.to_string()))
}

/// The download prepared by a queue job (one-to-one).
pub async fn find_by_job_id(
    pool: &SqlitePool,
    job_id: &JobId,
) -> Result<Option<Download>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE job_id = ");
    query.push_bind(job_id.to_string());
    query
        .build_query_as::<Download>()
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// A live ready artifact for the same rendition (reuse instead of re-encoding).
pub async fn find_ready_for_rendition(
    pool: &SqlitePool,
    user_id: &UserId,
    item_id: &ItemId,
    rendition_hash: &str,
    now: i64,
) -> Result<Option<Download>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE user_id = ");
    query.push_bind(user_id.to_string());
    query.push(" AND media_item_id = ");
    query.push_bind(item_id.to_string());
    query.push(" AND rendition_hash = ");
    query.push_bind(rendition_hash.to_owned());
    query.push(" AND ready_at IS NOT NULL AND expires_at > ");
    query.push_bind(now);
    query.push(" ORDER BY ready_at DESC LIMIT 1");
    query
        .build_query_as::<Download>()
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The caller's downloads that are still retained (unfinished rows included).
pub async fn find_active_by_user(
    pool: &SqlitePool,
    user_id: UserId,
    now: i64,
    is_admin: bool,
    restriction: Option<&mariner_types::ContentRestriction>,
    page: mariner_types::PageWindow,
) -> Result<Vec<Download>, ModelError> {
    use crate::models::media_metadata::{
        push_content_rating_filter, push_content_rating_filter_on, push_content_rating_join,
    };
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE user_id = ");
    query.push_bind(user_id.to_string());
    query.push(" AND expires_at > ");
    query.push_bind(now);
    // Apply grants and both rating ceilings before LIMIT, including for the
    // lookahead row. Hidden downloads must never affect page boundaries.
    query.push(" AND EXISTS (SELECT 1 FROM media_items mi");
    push_content_rating_join(&mut query, restriction, "mi.id");
    if restriction.is_some() {
        query.push(" LEFT JOIN tv_seasons ts ON ts.id = mi.season_id LEFT JOIN tv_shows sh ON sh.id = ts.show_id");
    }
    query.push(" WHERE mi.id = downloads.media_item_id");
    if !is_admin {
        query.push(" AND EXISTS (SELECT 1 FROM user_libraries ul WHERE ul.user_id = downloads.user_id AND ul.library_id = mi.library_id)");
    }
    push_content_rating_filter(&mut query, restriction);
    push_content_rating_filter_on(&mut query, restriction, "sh.content_rating");
    query.push(") ORDER BY created_at DESC, id DESC LIMIT ");
    query.push_bind(page.fetch_limit());
    query.push(" OFFSET ");
    query.push_bind(page.offset());
    query
        .build_query_as::<Download>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Number of a user's copies currently being prepared (queued or running).
/// Failed/cancelled rows do not count — only work competing for the encode
/// slot. Backs the per-user admission cap.
pub async fn count_in_flight_for_user(
    pool: &SqlitePool,
    user_id: &UserId,
) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" \
         FROM downloads d JOIN jobs j ON j.id = d.job_id \
         WHERE d.user_id = ?1 AND d.ready_at IS NULL \
         AND j.status IN ('queued', 'running')",
        user_id.as_str()
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Record the finished artifact and re-base retention on `ready_at`.
pub async fn mark_ready(
    write_actor: &WriteActorHandle,
    id: &DownloadId,
    file_path: &str,
    file_size: i64,
    ready_at: i64,
    expires_at: i64,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::Downloads,
            vec!["file_path", "file_size", "ready_at", "expires_at"],
            vec![
                text(file_path),
                SqlValue::integer(file_size),
                SqlValue::integer(ready_at),
                SqlValue::integer(expires_at),
            ],
            vec!["id"],
            vec![text(id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

pub async fn set_job_id(
    write_actor: &WriteActorHandle,
    id: &DownloadId,
    job_id: &JobId,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::High,
            TableName::Downloads,
            vec!["job_id"],
            vec![text(job_id)],
            vec!["id"],
            vec![text(id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Bytes reserved by unfinished downloads (the admission ledger). A terminal job
/// can never produce an artifact, so its estimate is released immediately
/// instead of squatting in the budget until `expires_at`.
pub async fn reserved_bytes(pool: &SqlitePool, now: i64) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COALESCE(SUM(d.estimated_bytes), 0) AS \"total!: i64\" \
         FROM downloads d \
         LEFT JOIN jobs j ON j.id = d.job_id \
         WHERE d.ready_at IS NULL AND d.expires_at > ?1 \
           AND (j.id IS NULL OR j.status IN ('queued', 'running'))",
        now
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn ready_bytes_for_user(
    pool: &SqlitePool,
    user_id: &UserId,
    now: i64,
) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COALESCE(SUM(COALESCE(file_size, estimated_bytes)), 0) AS \"total!: i64\" \
         FROM downloads \
         WHERE user_id = ?1 AND ready_at IS NOT NULL AND expires_at > ?2",
        user_id.to_string(),
        now
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Bytes held by every ready artifact (the global cache budget).
pub async fn total_ready_bytes(pool: &SqlitePool) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COALESCE(SUM(COALESCE(file_size, estimated_bytes)), 0) AS \"total!: i64\" \
         FROM downloads \
         WHERE ready_at IS NOT NULL"
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn reserved_bytes_for_user(
    pool: &SqlitePool,
    user_id: &UserId,
    now: i64,
) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COALESCE(SUM(d.estimated_bytes), 0) AS \"total!: i64\" \
         FROM downloads d \
         LEFT JOIN jobs j ON j.id = d.job_id \
         WHERE d.user_id = ?1 AND d.ready_at IS NULL AND d.expires_at > ?2 \
           AND (j.id IS NULL OR j.status IN ('queued', 'running'))",
        user_id.to_string(),
        now
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a download row (the caller removes the file first).
pub async fn delete_by_id(
    write_actor: &WriteActorHandle,
    id: DownloadId,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .delete(
            WritePriority::High,
            TableName::Downloads,
            vec!["id"],
            vec![text(&id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows > 0)
}

/// Ready rows in eviction order (oldest artifact first).
pub async fn find_ready_oldest(pool: &SqlitePool) -> Result<Vec<Download>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE ready_at IS NOT NULL ORDER BY ready_at ASC");
    query
        .build_query_as::<Download>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every artifact path currently referenced by a row (orphan-file sweep).
pub async fn all_file_paths(pool: &SqlitePool) -> Result<Vec<String>, ModelError> {
    sqlx::query_scalar!(
        "SELECT file_path AS \"file_path!: String\" \
         FROM downloads WHERE file_path IS NOT NULL"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every row past its retention deadline (the cleanup pass).
pub async fn find_expired(pool: &SqlitePool, now: i64) -> Result<Vec<Download>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE expires_at <= ");
    query.push_bind(now);
    query
        .build_query_as::<Download>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Rows orphaned by a crash between insert and enqueue (no job, never ready).
pub async fn find_orphans(pool: &SqlitePool, older_than: i64) -> Result<Vec<Download>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE job_id IS NULL AND ready_at IS NULL AND created_at < ");
    query.push_bind(older_than);
    query
        .build_query_as::<Download>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every download of one media item (item-delete cache cleanup).
pub async fn find_by_item_id(
    pool: &SqlitePool,
    item_id: ItemId,
) -> Result<Vec<Download>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE media_item_id = ");
    query.push_bind(item_id.to_string());
    query
        .build_query_as::<Download>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every download of many media items (library-delete cache cleanup).
pub async fn find_by_item_ids(
    pool: &SqlitePool,
    item_ids: &[ItemId],
) -> Result<Vec<Download>, ModelError> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE media_item_id IN (");
    let mut separated = query.separated(", ");
    for id in item_ids {
        separated.push_bind(id.to_string());
    }
    separated.push_unseparated(")");
    query
        .build_query_as::<Download>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every download of one user (user-delete cache cleanup).
pub async fn find_by_user_id(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<Vec<Download>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(DOWNLOAD_COLUMNS);
    query.push(" FROM downloads WHERE user_id = ");
    query.push_bind(user_id.to_string());
    query
        .build_query_as::<Download>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every download with its owner's name — the admin view (expired included).
pub async fn list_all(
    pool: &SqlitePool,
    page: mariner_types::PageWindow,
) -> Result<Vec<DownloadWithUser>, ModelError> {
    let limit = page.fetch_limit();
    let offset = page.offset();
    sqlx::query_as!(
        DownloadWithUser,
        "SELECT d.id AS \"id!: DownloadId\", d.user_id AS \"user_id!: UserId\", \
                d.media_item_id AS \"media_item_id!: ItemId\", \
                d.job_id AS \"job_id?: JobId\", \
                d.device_id AS \"device_id?: DeviceId\", \
                d.device_label AS \"device_label?: String\", \
                d.requested_session_id AS \"requested_session_id?: String\", \
                d.tier_name AS \"tier_name!: String\", \
                d.width AS \"width!: i64\", d.height AS \"height!: i64\", \
                d.video_bitrate_kbps AS \"video_bitrate_kbps!: i64\", \
                d.container AS \"container!: String\", \
                d.video_codec AS \"video_codec!: String\", \
                d.audio_codec AS \"audio_codec!: String\", \
                d.subtitle_track_id AS \"subtitle_track_id?: SubtitleId\", \
                d.hdr AS \"hdr!: bool\", \
                d.delivered_mode AS \"delivered_mode!: String\", \
                d.rendition_hash AS \"rendition_hash!: String\", \
                d.file_path AS \"file_path?: String\", \
                d.file_size AS \"file_size?: i64\", \
                d.estimated_bytes AS \"estimated_bytes!: i64\", \
                d.created_at AS \"created_at!: i64\", \
                d.ready_at AS \"ready_at?: i64\", \
                d.expires_at AS \"expires_at!: i64\", \
                u.username AS \"username!: String\", \
                j.status AS \"job_status?: JobStatus\", \
                j.waiting_reason AS \"job_waiting_reason?: WaitingReason\" \
         FROM downloads d JOIN users u ON u.id = d.user_id \
         LEFT JOIN jobs j ON j.id = d.job_id \
         ORDER BY d.created_at DESC, d.id DESC LIMIT ?1 OFFSET ?2",
        limit,
        offset
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count retained downloads across all users (admin overview).
pub async fn count_active(pool: &SqlitePool, now: i64) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM downloads WHERE expires_at > ?1",
        now
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
