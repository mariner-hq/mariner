use crate::domain::{LibraryId, ShowId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// A logical TV show (series), distinct from any single episode file.
/// Populated by the enrichment pipeline (MAR-024), not by the scanner.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct TvShow {
    pub id: ShowId,
    pub library_id: LibraryId,
    pub title: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new TV show row.
#[derive(Debug, Clone)]
pub struct NewTvShow {
    pub library_id: LibraryId,
    pub title: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Insert a new TV show and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewTvShow) -> Result<TvShow, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "INSERT INTO tv_shows (library_id, title, provider_id, provider, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         RETURNING id, library_id, title, provider_id, provider, created_at, updated_at",
    )
    .bind(new.library_id)
    .bind(&new.title)
    .bind(&new.provider_id)
    .bind(&new.provider)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a TV show by its id.
pub async fn find_by_id(pool: &SqlitePool, id: ShowId) -> Result<TvShow, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, created_at, updated_at \
         FROM tv_shows WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::TvShowNotFound(id.to_string()))
}

/// Find all TV shows belonging to a library.
pub async fn find_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, created_at, updated_at \
         FROM tv_shows WHERE library_id = ?1 ORDER BY title",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a TV show by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the show still has seasons — `ON DELETE RESTRICT`).
pub async fn delete(pool: &SqlitePool, id: ShowId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM tv_shows WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{LibraryId, ShowId};
    use crate::models::{library, LibraryType, NewLibrary};
    use crate::test_support;

    fn now() -> i64 {
        test_support::now_secs()
    }

    async fn seed_library(pool: &SqlitePool) -> LibraryId {
        let lib = library::insert(
            pool,
            &NewLibrary {
                name: "TV Shows".to_owned(),
                r#type: LibraryType::Tv,
                created_at: now(),
                updated_at: now(),
            },
        )
        .await
        .expect("seed library");
        lib.id
    }

    #[tokio::test]
    async fn insert_and_query_tv_show() {
        let pool = test_support::test_pool().await;
        let t = now();
        let lib_id = seed_library(&pool).await;

        let show = insert(
            &pool,
            &NewTvShow {
                library_id: lib_id,
                title: "Example Title".to_owned(),
                provider_id: Some("tmdb-tv-123".to_owned()),
                provider: Some("tmdb".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert TV show");

        assert_eq!(show.title, "Example Title");
        assert_eq!(show.library_id, lib_id);
        assert_eq!(show.provider_id.as_deref(), Some("tmdb-tv-123"));
        assert!(show.id > ShowId(0));

        let found = find_by_id(&pool, show.id).await.expect("find_by_id");
        assert_eq!(found.id, show.id);
        assert_eq!(found.title, "Example Title");
    }

    #[tokio::test]
    async fn find_by_id_returns_not_found_for_nonexistent_id() {
        let pool = test_support::test_pool().await;

        let err = find_by_id(&pool, ShowId(9999))
            .await
            .expect_err("should fail");
        assert!(
            matches!(&err, ModelError::TvShowNotFound(id) if id == "9999"),
            "expected TvShowNotFound(\"9999\"), got: {err}"
        );
    }

    #[tokio::test]
    async fn find_by_library_id_returns_shows() {
        let pool = test_support::test_pool().await;
        let t = now();
        let lib_id = seed_library(&pool).await;

        let _show_a = insert(
            &pool,
            &NewTvShow {
                library_id: lib_id,
                title: "Example Title".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show A");

        let _show_b = insert(
            &pool,
            &NewTvShow {
                library_id: lib_id,
                title: "Example Title".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show B");

        let shows = find_by_library_id(&pool, lib_id)
            .await
            .expect("find_by_library_id");
        assert_eq!(shows.len(), 2);
        assert_eq!(shows[0].title, "Example Title"); // ordered by title
        assert_eq!(shows[1].title, "Example Title");
    }

    #[tokio::test]
    async fn find_by_library_id_returns_empty_when_none() {
        let pool = test_support::test_pool().await;
        let lib_id = seed_library(&pool).await;

        let shows = find_by_library_id(&pool, lib_id)
            .await
            .expect("find_by_library_id");
        assert!(shows.is_empty());
    }

    #[tokio::test]
    async fn delete_show_succeeds_when_no_seasons() {
        let pool = test_support::test_pool().await;
        let t = now();
        let lib_id = seed_library(&pool).await;

        let show = insert(
            &pool,
            &NewTvShow {
                library_id: lib_id,
                title: "Example Title".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");

        delete(&pool, show.id).await.expect("delete should succeed");

        let err = find_by_id(&pool, show.id)
            .await
            .expect_err("should be gone");
        assert!(matches!(&err, ModelError::TvShowNotFound(_)));
    }

    #[tokio::test]
    async fn delete_nonexistent_show_is_noop() {
        let pool = test_support::test_pool().await;
        delete(&pool, ShowId(9999))
            .await
            .expect("delete of missing id should be Ok");
    }

    #[tokio::test]
    async fn delete_show_with_seasons_fails() {
        let pool = test_support::test_pool().await;
        let t = now();
        let lib_id = seed_library(&pool).await;

        let show = insert(
            &pool,
            &NewTvShow {
                library_id: lib_id,
                title: "Example Title".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");

        // Insert a season under the show.
        let season = crate::models::tv_season::insert(
            &pool,
            &crate::models::NewTvSeason {
                show_id: show.id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        // Attempt to delete the show — should fail with FK constraint.
        let err = delete(&pool, show.id)
            .await
            .expect_err("delete should fail");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("foreign") || msg.contains("constraint"),
            "expected foreign key constraint error, got: {err}"
        );

        // The show and season should still exist.
        let found = find_by_id(&pool, show.id).await.expect("show still exists");
        assert_eq!(found.title, "Example Title");

        // Clean up season for test isolation.
        crate::models::tv_season::delete(&pool, season.id)
            .await
            .expect("cleanup season");
    }
}
