use crate::domain::LibraryId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;
use std::str::FromStr;

#[cfg(test)]
use crate::models::NewMediaItem;

/// Bridge `LibraryType` to/from SQLite TEXT via the existing string representation.
impl sqlx::Type<sqlx::Sqlite> for LibraryType {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for LibraryType {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let s = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        LibraryType::from_str(&s).map_err(|e| e.to_string().into())
    }
}

/// Discriminator for the type of media a library holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryType {
    Movie,
    Tv,
    Music,
    Other,
}

impl LibraryType {
    /// Return the SQL-compatible string representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            LibraryType::Movie => "movie",
            LibraryType::Tv => "tv",
            LibraryType::Music => "music",
            LibraryType::Other => "other",
        }
    }
}

impl FromStr for LibraryType {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "movie" => Ok(LibraryType::Movie),
            "tv" => Ok(LibraryType::Tv),
            "music" => Ok(LibraryType::Music),
            "other" => Ok(LibraryType::Other),
            other => Err(ModelError::InvalidLibraryType(other.to_owned())),
        }
    }
}

/// A named media root (e.g. "Movies", "TV Shows", "Music").
/// One row per configured folder.
/// Names are unique — they serve as the human-facing identifier in the UI.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Library {
    pub id: LibraryId,
    pub name: String,
    pub r#type: LibraryType,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new library row.
#[derive(Debug, Clone)]
pub struct NewLibrary {
    pub name: String,
    pub r#type: LibraryType,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Return the current Unix time in seconds, or a `DatabaseError` if the system
/// clock is before the Unix epoch (practically impossible on modern hardware).
fn now_or_err() -> Result<i64, ModelError> {
    crate::util::now_secs()
}

/// Insert a new library and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewLibrary) -> Result<Library, ModelError> {
    let now = new.created_at;
    let type_str = new.r#type.as_str();

    sqlx::query_as::<_, Library>(
        "INSERT INTO libraries (name, type, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4) \
         RETURNING id, name, type, created_at, updated_at",
    )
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
    .bind(id)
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
            .bind(params.id)
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?
            .rows_affected();

    if rows_affected == 0 {
        return Err(ModelError::LibraryNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id).await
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;

    #[tokio::test]
    async fn insert_and_query_library() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let new_lib = NewLibrary {
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            created_at: t,
            updated_at: t,
        };
        let lib = insert(&pool, &new_lib).await.expect("insert library");

        assert_eq!(lib.name, "Movies");
        assert_eq!(lib.r#type, LibraryType::Movie);
        assert_eq!(lib.created_at, t);
        assert_eq!(lib.updated_at, t);
        assert!(lib.id > LibraryId(0), "should have a generated id");

        // Verify find_by_id round-trips.
        let found = find_by_id(&pool, lib.id).await.expect("find_by_id");
        assert_eq!(found.id, lib.id);
    }

    #[tokio::test]
    async fn insert_duplicate_name_is_rejected() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("first insert");

        let err = insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect_err("duplicate name should be rejected");

        assert!(
            matches!(&err, ModelError::DatabaseError(msg) if msg.contains("UNIQUE")),
            "expected DatabaseError with UNIQUE violation, got {err:?}"
        );
    }

    #[tokio::test]
    async fn find_by_id_returns_not_found_for_nonexistent_id() {
        let pool = test_support::test_pool().await;

        let err = find_by_id(&pool, LibraryId(9999))
            .await
            .expect_err("should fail");

        assert!(
            matches!(&err, ModelError::LibraryNotFound(id) if id == "9999"),
            "expected LibraryNotFound(\"9999\"), got: {err}"
        );
    }

    #[tokio::test]
    async fn find_by_name_returns_not_found_for_nonexistent_name() {
        let pool = test_support::test_pool().await;

        let err = find_by_name(&pool, "DoesNotExist")
            .await
            .expect_err("should fail");

        assert!(
            matches!(&err, ModelError::LibraryNotFound(name) if name == "DoesNotExist"),
            "expected LibraryNotFound(\"DoesNotExist\"), got: {err}"
        );
    }

    #[tokio::test]
    async fn find_all_returns_all_libraries() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let _a = insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert Movies");

        let _b = insert(
            &pool,
            &NewLibrary {
                name: "TV Shows".to_owned(),
                r#type: LibraryType::Tv,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert TV Shows");

        let all = find_all(&pool).await.expect("find_all");
        assert_eq!(all.len(), 2);

        // Ordered by name.
        assert_eq!(all[0].name, "Movies");
        assert_eq!(all[1].name, "TV Shows");
    }

    #[tokio::test]
    async fn find_all_returns_empty_vec_when_empty() {
        let pool = test_support::test_pool().await;

        let all = find_all(&pool).await.expect("find_all on empty db");
        assert!(all.is_empty());
    }

    #[tokio::test]
    async fn update_library_name_and_type() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let updated = update(
            &pool,
            &UpdateLibrary {
                id: lib.id,
                name: "Films".to_owned(),
                r#type: LibraryType::Other,
            },
        )
        .await
        .expect("update library");

        assert_eq!(updated.id, lib.id);
        assert_eq!(updated.name, "Films");
        assert_eq!(updated.r#type, LibraryType::Other);
        // created_at is preserved.
        assert_eq!(updated.created_at, lib.created_at);
        // updated_at moved forward.
        assert!(
            updated.updated_at >= lib.updated_at,
            "updated_at should not have regressed"
        );
    }

    #[tokio::test]
    async fn update_nonexistent_library_returns_not_found() {
        let pool = test_support::test_pool().await;

        let err = update(
            &pool,
            &UpdateLibrary {
                id: LibraryId(9999),
                name: "Ghost".to_owned(),
                r#type: LibraryType::Music,
            },
        )
        .await
        .expect_err("should fail");

        assert!(
            matches!(&err, ModelError::LibraryNotFound(id) if id == "9999"),
            "expected LibraryNotFound(\"9999\"), got: {err}"
        );
    }

    #[tokio::test]
    async fn delete_library_without_media_succeeds() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = insert(
            &pool,
            &NewLibrary {
                name: "Music".to_owned(),
                r#type: LibraryType::Music,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        delete(&pool, lib.id).await.expect("delete should succeed");

        // Verify it's actually gone.
        let err = find_by_id(&pool, lib.id).await.expect_err("should be gone");
        assert!(matches!(&err, ModelError::LibraryNotFound(_)));
    }

    #[tokio::test]
    async fn delete_nonexistent_library_is_noop() {
        let pool = test_support::test_pool().await;

        // Deleting a non-existent id is not an error — DELETE matches zero rows.
        delete(&pool, LibraryId(9999))
            .await
            .expect("delete of missing id should be Ok");
    }

    #[tokio::test]
    async fn delete_library_with_media_items_fails() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        // Insert a media item so the FK constraint triggers.
        let _item = crate::models::media_item::insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/movies/test.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        // Attempt to delete the library — should fail with FK constraint.
        let err = delete(&pool, lib.id).await.expect_err("delete should fail");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("foreign") || msg.contains("constraint"),
            "expected foreign key constraint error, got: {err}"
        );

        // The library and media item should still exist.
        let found = find_by_id(&pool, lib.id)
            .await
            .expect("library still exists");
        assert_eq!(found.name, "Movies");
    }

    #[tokio::test]
    async fn count_returns_zero_on_empty_database() {
        let pool = test_support::test_pool().await;
        let cnt = count(&pool).await.expect("count");
        assert_eq!(cnt, 0);
    }

    #[tokio::test]
    async fn count_returns_nonzero_after_inserts() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert Movies");

        insert(
            &pool,
            &NewLibrary {
                name: "Books".to_owned(),
                r#type: LibraryType::Other,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert Books");

        let cnt = count(&pool).await.expect("count");
        assert_eq!(cnt, 2);
    }
}
