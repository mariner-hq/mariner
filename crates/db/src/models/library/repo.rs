use super::model::{Library, LibraryType, NewLibrary, PipelineStatus, ScanStatus};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand, WritePriority};
use crate::LibraryId;
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Return the current Unix time in seconds, or a `DatabaseError` if the system
/// clock is before the Unix epoch (practically impossible on modern hardware).
fn now_or_err() -> Result<i64, ModelError> {
    crate::util::now_secs()
}

/// Map a write error: a UNIQUE violation on `libraries.name` becomes the
/// typed `DuplicateLibrary` error (→ 409); everything else stays a generic
/// database error (→ 500).
fn map_write_error(e: crate::write_actor::WriteError, name: &str) -> ModelError {
    if e.is_unique_violation() {
        ModelError::DuplicateLibrary(name.to_owned())
    } else {
        ModelError::DatabaseError(e.to_string())
    }
}

/// Insert a new library and return the full row with its generated id.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewLibrary,
) -> Result<Library, ModelError> {
    let id = LibraryId::new();
    let type_str = new.r#type.as_str();

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::Libraries,
            columns: vec![
                "id",
                "name",
                "type",
                "path",
                "trickplay_enabled",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(&new.name),
                SqlValue::text(type_str),
                SqlValue::text(&new.path),
                SqlValue::integer(if new.trickplay_enabled { 1 } else { 0 }),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    match rx.await {
        Ok(Ok(_)) => Ok(Library {
            id,
            name: new.name.clone(),
            r#type: new.r#type,
            path: new.path.clone(),
            trickplay_enabled: new.trickplay_enabled,
            last_scan_at: None,
            scan_status: ScanStatus::Idle,
            enrichment_status: PipelineStatus::Idle,
            enrichment_done: 0,
            enrichment_total: 0,
            enrichment_failed: 0,
            enrichment_episodes_written: 0,
            probe_status: PipelineStatus::Idle,
            probe_done: 0,
            probe_total: 0,
            probe_failed: 0,
            created_at: new.created_at,
            updated_at: new.updated_at,
        }),
        Ok(Err(e)) => Err(map_write_error(e, &new.name)),
        Err(_) => Err(ModelError::DatabaseError("write actor stopped".to_string())),
    }
}

/// Find a library by its id.
///
/// Compile-time checked against the checked-in `.sqlx` offline metadata.
pub async fn find_by_id(pool: &SqlitePool, id: LibraryId) -> Result<Library, ModelError> {
    sqlx::query_as!(
        Library,
        "SELECT id AS \"id!: LibraryId\", \
                name AS \"name!: String\", \
                type AS \"type!: LibraryType\", \
                path AS \"path!: String\", \
                trickplay_enabled AS \"trickplay_enabled!: bool\", \
                last_scan_at AS \"last_scan_at?: i64\", \
                scan_status AS \"scan_status!: ScanStatus\", \
                enrichment_status AS \"enrichment_status!: PipelineStatus\", \
                enrichment_done AS \"enrichment_done!: i64\", \
                enrichment_total AS \"enrichment_total!: i64\", \
                enrichment_failed AS \"enrichment_failed!: i64\", \
                enrichment_episodes_written AS \"enrichment_episodes_written!: i64\", \
                probe_status AS \"probe_status!: PipelineStatus\", \
                probe_done AS \"probe_done!: i64\", \
                probe_total AS \"probe_total!: i64\", \
                probe_failed AS \"probe_failed!: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM libraries WHERE id = ?1",
        id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::LibraryNotFound(id.to_string()))
}

/// Find a library by its name.
///
/// Returns `LibraryNotFound` if no library with the given name exists.
/// Because `libraries.name` has a `UNIQUE` constraint, this is always
/// a single-row lookup when the name does exist.
// Used by mariner-bench via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Library, ModelError> {
    sqlx::query_as::<_, Library>(
        "SELECT id, name, type, path, trickplay_enabled, last_scan_at, scan_status, \
                enrichment_status, enrichment_done, enrichment_total, enrichment_failed, enrichment_episodes_written, \
                probe_status, probe_done, probe_total, probe_failed, \
                created_at, updated_at \
         FROM libraries WHERE name = ?1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::LibraryNotFound(name.to_owned()))
}

/// Find a library by its root path.
///
/// Returns `Ok(None)` when no library has the given path — used by the
/// startup config import to avoid creating duplicate rows across boots,
/// where absence is a normal case, not an error.
pub async fn find_by_path(pool: &SqlitePool, path: &str) -> Result<Option<Library>, ModelError> {
    sqlx::query_as::<_, Library>(
        "SELECT id, name, type, path, trickplay_enabled, last_scan_at, scan_status, \
                enrichment_status, enrichment_done, enrichment_total, enrichment_failed, enrichment_episodes_written, \
                probe_status, probe_done, probe_total, probe_failed, \
                created_at, updated_at \
         FROM libraries WHERE path = ?1",
    )
    .bind(path)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Return all libraries ordered by name.
///
/// Compile-time checked against the checked-in `.sqlx` offline metadata.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Library>, ModelError> {
    sqlx::query_as!(
        Library,
        "SELECT id AS \"id!: LibraryId\", \
                name AS \"name!: String\", \
                type AS \"type!: LibraryType\", \
                path AS \"path!: String\", \
                trickplay_enabled AS \"trickplay_enabled!: bool\", \
                last_scan_at AS \"last_scan_at?: i64\", \
                scan_status AS \"scan_status!: ScanStatus\", \
                enrichment_status AS \"enrichment_status!: PipelineStatus\", \
                enrichment_done AS \"enrichment_done!: i64\", \
                enrichment_total AS \"enrichment_total!: i64\", \
                enrichment_failed AS \"enrichment_failed!: i64\", \
                enrichment_episodes_written AS \"enrichment_episodes_written!: i64\", \
                probe_status AS \"probe_status!: PipelineStatus\", \
                probe_done AS \"probe_done!: i64\", \
                probe_total AS \"probe_total!: i64\", \
                probe_failed AS \"probe_failed!: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM libraries ORDER BY name"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Fields for updating an existing library.
#[derive(Debug, Clone)]
pub struct UpdateLibrary {
    pub id: LibraryId,
    pub name: String,
    pub r#type: LibraryType,
    /// New root path; `None` keeps the current value.
    pub path: Option<String>,
    /// Per-library trickplay toggle; `None` keeps the current value.
    pub trickplay_enabled: Option<bool>,
}

/// Update a library's name, type, optionally its path and trickplay toggle,
/// returning the updated row.
///
/// Returns `ModelError::LibraryNotFound` if no library with the given id exists.
pub async fn update(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    params: &UpdateLibrary,
) -> Result<Library, ModelError> {
    let now = now_or_err()?;
    let type_str = params.r#type.as_str();

    let rows = match (&params.path, params.trickplay_enabled) {
        (Some(path), Some(tp)) => {
            write_actor
                .update(
                    WritePriority::High,
                    TableName::Libraries,
                    vec!["name", "type", "path", "trickplay_enabled", "updated_at"],
                    vec![
                        SqlValue::text(&params.name),
                        SqlValue::text(type_str),
                        SqlValue::text(path),
                        SqlValue::integer(if tp { 1 } else { 0 }),
                        SqlValue::integer(now),
                    ],
                    vec!["id"],
                    vec![SqlValue::text(params.id.to_string())],
                )
                .await
        }
        (Some(path), None) => {
            write_actor
                .update(
                    WritePriority::High,
                    TableName::Libraries,
                    vec!["name", "type", "path", "updated_at"],
                    vec![
                        SqlValue::text(&params.name),
                        SqlValue::text(type_str),
                        SqlValue::text(path),
                        SqlValue::integer(now),
                    ],
                    vec!["id"],
                    vec![SqlValue::text(params.id.to_string())],
                )
                .await
        }
        (None, Some(tp)) => {
            write_actor
                .update(
                    WritePriority::High,
                    TableName::Libraries,
                    vec!["name", "type", "trickplay_enabled", "updated_at"],
                    vec![
                        SqlValue::text(&params.name),
                        SqlValue::text(type_str),
                        SqlValue::integer(if tp { 1 } else { 0 }),
                        SqlValue::integer(now),
                    ],
                    vec!["id"],
                    vec![SqlValue::text(params.id.to_string())],
                )
                .await
        }
        (None, None) => {
            write_actor
                .update(
                    WritePriority::High,
                    TableName::Libraries,
                    vec!["name", "type", "updated_at"],
                    vec![
                        SqlValue::text(&params.name),
                        SqlValue::text(type_str),
                        SqlValue::integer(now),
                    ],
                    vec!["id"],
                    vec![SqlValue::text(params.id.to_string())],
                )
                .await
        }
    }
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::LibraryNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id.clone()).await
}

/// Set the live scan status (`idle`/`scanning`) for a library.
///
/// Written by the scan orchestrator at pipeline start/end so the status
/// survives SSE reconnects (the SSE stream is live-only).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn set_scan_status(
    write_actor: &WriteActorHandle,
    id: LibraryId,
    status: ScanStatus,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::Low,
            TableName::Libraries,
            vec!["scan_status"],
            vec![SqlValue::text(status.as_str())],
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Record a completed scan: set `last_scan_at` and return status to `idle`.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn record_scan_completed(
    write_actor: &WriteActorHandle,
    id: LibraryId,
    now: i64,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::Low,
            TableName::Libraries,
            vec!["last_scan_at", "scan_status", "updated_at"],
            vec![
                SqlValue::integer(now),
                SqlValue::text("idle"),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete a library and every database row that references it or its media
/// items, in FK order, inside one transaction.
///
/// Order matters — most item-scoped FKs are `ON DELETE RESTRICT`, with the
/// documented CASCADE exceptions handling the rest:
/// 1. `share_tokens` — both scopes RESTRICT on `libraries`/`media_items`.
/// 2. `metadata_overrides` + `media_metadata` — RESTRICT on `media_item_id`.
/// 3. `media_items` — CASCADE clears collection_items, media_item_genres,
///    media_item_cast/crew, technical info + tracks, user_favorites,
///    playback_state, subtitles, trickplay, downloads.
/// 4. `tv_seasons` / `tv_shows` — library-scoped RESTRICT chains.
/// 5. the library row — `media_items.library_id` / `tv_shows.library_id` are
///    RESTRICT, so items and shows must go first. `user_libraries` CASCADE.
///
/// Artists, albums, genres and people are deliberately NOT deleted: they are
/// name-keyed shared resources that may span libraries.
pub async fn delete_cascade(
    write_actor: &WriteActorHandle,
    id: LibraryId,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::DeleteLibrary {
            library_id: id,
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Count all libraries (used by migration tests).
///
/// Compile-time checked against the `.sqlx` offline metadata — a `query!`
/// (scalar) example alongside the `query_as!` struct mappings.
pub async fn count(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row = sqlx::query!("SELECT COUNT(*) AS \"count!: i64\" FROM libraries")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.count)
}
