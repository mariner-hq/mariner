use super::model::{Library, LibraryType, NewLibrary, ScanStatus};
use crate::domain::LibraryId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// Library repository functions
// ---------------------------------------------------------------------------

/// Return the current Unix time in seconds, or a `DatabaseError` if the system
/// clock is before the Unix epoch (practically impossible on modern hardware).
fn now_or_err() -> Result<i64, ModelError> {
    crate::util::now_secs()
}

/// Map an insert error: a UNIQUE violation on `libraries.name` becomes the
/// typed `DuplicateLibrary` error (→ 409); everything else stays a generic
/// database error (→ 500).
fn map_insert_error(e: sqlx::Error, name: &str) -> ModelError {
    let msg = e.to_string();
    if msg.contains("UNIQUE constraint failed: libraries.name") {
        ModelError::DuplicateLibrary(name.to_owned())
    } else {
        ModelError::DatabaseError(msg)
    }
}

/// Insert a new library and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewLibrary) -> Result<Library, ModelError> {
    let now = new.created_at;
    let type_str = new.r#type.as_str();
    let id = LibraryId::new();

    sqlx::query_as::<_, Library>(
        "INSERT INTO libraries (id, name, type, path, trickplay_enabled, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             RETURNING id, name, type, path, trickplay_enabled, last_scan_at, scan_status, created_at, updated_at",
    )
    .bind(id)
    .bind(&new.name)
    .bind(type_str)
    .bind(&new.path)
    .bind(new.trickplay_enabled)
    .bind(now)
    .bind(now)
    .fetch_one(pool)
    .await
    .map_err(|e| map_insert_error(e, &new.name))
}

/// Find a library by its id.
pub async fn find_by_id(pool: &SqlitePool, id: LibraryId) -> Result<Library, ModelError> {
    sqlx::query_as::<_, Library>(
        "SELECT id, name, type, path, trickplay_enabled, last_scan_at, scan_status, created_at, updated_at \
         FROM libraries WHERE id = ?1",
    )
    .bind(id.clone())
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
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Library, ModelError> {
    sqlx::query_as::<_, Library>(
        "SELECT id, name, type, path, trickplay_enabled, last_scan_at, scan_status, created_at, updated_at \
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
/// startup config import (MAR-101) to avoid creating duplicate rows across
/// boots, where absence is a normal case, not an error.
pub async fn find_by_path(pool: &SqlitePool, path: &str) -> Result<Option<Library>, ModelError> {
    sqlx::query_as::<_, Library>(
        "SELECT id, name, type, path, trickplay_enabled, last_scan_at, scan_status, created_at, updated_at \
         FROM libraries WHERE path = ?1",
    )
    .bind(path)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Return all libraries ordered by name.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Library>, ModelError> {
    sqlx::query_as::<_, Library>(
        "SELECT id, name, type, path, trickplay_enabled, last_scan_at, scan_status, created_at, updated_at \
         FROM libraries ORDER BY name",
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
}

/// Update a library's name, type, and optionally its path, returning the
/// updated row.
///
/// Returns `ModelError::LibraryNotFound` if no library with the given id exists.
pub async fn update(pool: &SqlitePool, params: &UpdateLibrary) -> Result<Library, ModelError> {
    let now = now_or_err()?;
    let type_str = params.r#type.as_str();

    let rows_affected = sqlx::query(
        "UPDATE libraries SET name = ?1, type = ?2, path = COALESCE(?3, path), updated_at = ?4 \
         WHERE id = ?5",
    )
    .bind(&params.name)
    .bind(type_str)
    .bind(params.path.as_deref())
    .bind(now)
    .bind(params.id.clone())
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .rows_affected();

    if rows_affected == 0 {
        return Err(ModelError::LibraryNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id.clone()).await
}

/// Set the live scan status (`idle`/`scanning`) for a library (MAR-101).
///
/// Written by the scan orchestrator at pipeline start/end so the status
/// survives SSE reconnects (the SSE stream is live-only, MAR-048).
pub async fn set_scan_status(
    pool: &SqlitePool,
    id: LibraryId,
    status: ScanStatus,
) -> Result<(), ModelError> {
    sqlx::query("UPDATE libraries SET scan_status = ?1 WHERE id = ?2")
        .bind(status.as_str())
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Record a completed scan: set `last_scan_at` and return status to `idle`.
pub async fn record_scan_completed(
    pool: &SqlitePool,
    id: LibraryId,
    now: i64,
) -> Result<(), ModelError> {
    sqlx::query(
        "UPDATE libraries SET last_scan_at = ?1, scan_status = 'idle', updated_at = ?1 \
         WHERE id = ?2",
    )
    .bind(now)
    .bind(id)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete a library and every database row that references it or its media
/// items, in FK order, inside one transaction (MAR-101).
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
pub async fn delete_cascade(pool: &SqlitePool, id: LibraryId) -> Result<(), ModelError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let statements = [
        "DELETE FROM share_tokens WHERE library_id = ?1 \
             OR item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
        "DELETE FROM metadata_overrides \
             WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
        "DELETE FROM media_metadata \
             WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
        "DELETE FROM media_items WHERE library_id = ?1",
        "DELETE FROM tv_seasons \
             WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1)",
        "DELETE FROM tv_shows WHERE library_id = ?1",
        "DELETE FROM libraries WHERE id = ?1",
    ];

    for statement in statements {
        sqlx::query(statement)
            .bind(id.clone())
            .execute(&mut *tx)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }

    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Count all libraries (used by migration tests).
pub async fn count(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM libraries")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}
