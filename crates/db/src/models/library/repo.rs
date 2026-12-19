use super::model::{Library, LibraryType, NewLibrary, PipelineStatus, ScanStatus};
use crate::LibraryId;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand, WritePriority};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Unix now in seconds, or a `DatabaseError` if the clock is before the epoch.
fn now_or_err() -> Result<i64, ModelError> {
    crate::util::now_secs()
}

/// A UNIQUE violation on `libraries.name` becomes `DuplicateLibrary` (409);
/// everything else stays a generic database error.
fn map_write_error(e: crate::write_actor::WriteError, name: &str) -> ModelError {
    if e.is_unique_violation() {
        ModelError::DuplicateLibrary(name.to_owned())
    } else {
        ModelError::from(e)
    }
}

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
                "language",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(&new.name),
                SqlValue::text(type_str),
                SqlValue::text(&new.path),
                SqlValue::integer(if new.trickplay_enabled { 1 } else { 0 }),
                SqlValue::opt_text(new.language.as_deref()),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;

    match rx.await {
        Ok(Ok(_)) => Ok(Library {
            id,
            name: new.name.clone(),
            r#type: new.r#type,
            path: new.path.clone(),
            trickplay_enabled: new.trickplay_enabled,
            language: new.language.clone(),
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
        Err(_) => Err(ModelError::WriteUnavailable(
            "write actor stopped".to_string(),
        )),
    }
}

pub async fn find_by_id(pool: &SqlitePool, id: LibraryId) -> Result<Library, ModelError> {
    sqlx::query_as!(
        Library,
        "SELECT id AS \"id!: LibraryId\", \
                name AS \"name!: String\", \
                type AS \"type!: LibraryType\", \
                path AS \"path!: String\", \
                trickplay_enabled AS \"trickplay_enabled!: bool\", \
                language AS \"language?: String\", \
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
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::LibraryNotFound(id.to_string()))
}

/// Find by name; `libraries.name` is UNIQUE, so a hit is always a single row.
// Used by mariner-bench via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Library, ModelError> {
    sqlx::query_as!(
        Library,
        "SELECT id AS \"id!: LibraryId\", \
                name AS \"name!: String\", \
                type AS \"type!: LibraryType\", \
                path AS \"path!: String\", \
                trickplay_enabled AS \"trickplay_enabled!: bool\", \
                language AS \"language?: String\", \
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
         FROM libraries WHERE name = ?1",
        name
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::LibraryNotFound(name.to_owned()))
}

/// Find by root path; `Ok(None)` when absent, which is the normal case during
/// startup config import.
pub async fn find_by_path(pool: &SqlitePool, path: &str) -> Result<Option<Library>, ModelError> {
    sqlx::query_as!(
        Library,
        "SELECT id AS \"id!: LibraryId\", \
                name AS \"name!: String\", \
                type AS \"type!: LibraryType\", \
                path AS \"path!: String\", \
                trickplay_enabled AS \"trickplay_enabled!: bool\", \
                language AS \"language?: String\", \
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
         FROM libraries WHERE path = ?1",
        path
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
}

pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Library>, ModelError> {
    sqlx::query_as!(
        Library,
        "SELECT id AS \"id!: LibraryId\", \
                name AS \"name!: String\", \
                type AS \"type!: LibraryType\", \
                path AS \"path!: String\", \
                trickplay_enabled AS \"trickplay_enabled!: bool\", \
                language AS \"language?: String\", \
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
    .map_err(ModelError::from)
}

#[derive(Debug, Clone)]
pub struct UpdateLibrary {
    pub id: LibraryId,
    pub name: String,
    pub r#type: LibraryType,
    /// New root path; `None` keeps the current value.
    pub path: Option<String>,
    /// `None` keeps the current trickplay toggle.
    pub trickplay_enabled: Option<bool>,
    /// `None` keeps the current language; `Some(None)` clears to inherit the
    /// server fallback; `Some(Some(code))` sets a normalized code.
    pub language: Option<Option<String>>,
}

/// Update name and type, and optionally path and the trickplay toggle;
/// `LibraryNotFound` when the id does not exist.
pub async fn update(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    params: &UpdateLibrary,
) -> Result<Library, ModelError> {
    let now = now_or_err()?;
    let type_str = params.r#type.as_str();

    let mut columns: Vec<&str> = vec!["name", "type", "updated_at"];
    let mut values: Vec<SqlValue> = vec![
        SqlValue::text(&params.name),
        SqlValue::text(type_str),
        SqlValue::integer(now),
    ];
    if let Some(path) = &params.path {
        columns.push("path");
        values.push(SqlValue::text(path));
    }
    if let Some(tp) = params.trickplay_enabled {
        columns.push("trickplay_enabled");
        values.push(SqlValue::integer(if tp { 1 } else { 0 }));
    }
    if let Some(language) = &params.language {
        columns.push("language");
        values.push(SqlValue::opt_text(language.as_deref()));
    }
    let rows = write_actor
        .update(
            WritePriority::High,
            TableName::Libraries,
            columns,
            values,
            vec!["id"],
            vec![SqlValue::text(params.id.to_string())],
        )
        .await
        .map_err(ModelError::from)?;

    if rows == 0 {
        return Err(ModelError::LibraryNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id.clone()).await
}

/// Set the live scan status at pipeline start/end, so it survives SSE
/// reconnects.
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
        .map_err(ModelError::from)?;
    Ok(())
}

/// Record a completed scan: `last_scan_at` = now, status back to `idle`.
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
        .map_err(ModelError::from)?;
    Ok(())
}

/// Delete a library and every row under it, in FK order, inside one transaction:
/// most item-scoped FKs are `ON DELETE RESTRICT`, so share tokens and metadata go
/// first, then items (with their CASCADE children), then seasons/shows, then the
/// library. Artists, albums, genres and people are shared name-keyed resources
/// and deliberately survive.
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Count all libraries (used by migration tests).
pub async fn count(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row = sqlx::query!("SELECT COUNT(*) AS \"count!: i64\" FROM libraries")
        .fetch_one(pool)
        .await
        .map_err(ModelError::from)?;
    Ok(row.count)
}
