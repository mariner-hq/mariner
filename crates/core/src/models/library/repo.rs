use super::model::{Library, LibraryType, NewLibrary};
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

/// Insert a new library and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewLibrary) -> Result<Library, ModelError> {
    let now = new.created_at;
    let type_str = new.r#type.as_str();
    let id = LibraryId::new();

    sqlx::query_as::<_, Library>(
        "INSERT INTO libraries (id, name, type, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             RETURNING id, name, type, created_at, updated_at",
    )
    .bind(id)
    .bind(&new.name)
    .bind(type_str)
    .bind(now)
    .bind(now)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a library by its id.
pub async fn find_by_id(pool: &SqlitePool, id: LibraryId) -> Result<Library, ModelError> {
    sqlx::query_as::<_, Library>(
        "SELECT id, name, type, created_at, updated_at FROM libraries WHERE id = ?1",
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
        "SELECT id, name, type, created_at, updated_at FROM libraries WHERE name = ?1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::LibraryNotFound(name.to_owned()))
}

/// Return all libraries ordered by name.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Library>, ModelError> {
    sqlx::query_as::<_, Library>(
        "SELECT id, name, type, created_at, updated_at FROM libraries ORDER BY name",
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
}

/// Update a library's name and type, returning the updated row.
///
/// Returns `ModelError::LibraryNotFound` if no library with the given id exists.
pub async fn update(pool: &SqlitePool, params: &UpdateLibrary) -> Result<Library, ModelError> {
    let now = now_or_err()?;
    let type_str = params.r#type.as_str();

    let rows_affected =
        sqlx::query("UPDATE libraries SET name = ?1, type = ?2, updated_at = ?3 WHERE id = ?4")
            .bind(&params.name)
            .bind(type_str)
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

/// Delete a library by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the library still has media items — `ON DELETE RESTRICT`).
pub async fn delete(pool: &SqlitePool, id: LibraryId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM libraries WHERE id = ?1")
        .bind(id)
        .execute(pool)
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
