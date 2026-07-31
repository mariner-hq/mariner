use crate::domain::ArtistId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// A music artist. Artists are global entities (no library_id) — they can
/// appear in multiple libraries. Populated by the enrichment pipeline (MAR-024),
/// not by the scanner.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Artist {
    pub id: ArtistId,
    pub name: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new artist row.
#[derive(Debug, Clone)]
pub struct NewArtist {
    pub name: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Insert a new artist and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewArtist) -> Result<Artist, ModelError> {
    sqlx::query_as::<_, Artist>(
        "INSERT INTO artists (name, provider_id, provider, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         RETURNING id, name, provider_id, provider, created_at, updated_at",
    )
    .bind(&new.name)
    .bind(&new.provider_id)
    .bind(&new.provider)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an artist by its id.
pub async fn find_by_id(pool: &SqlitePool, id: ArtistId) -> Result<Artist, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
         FROM artists WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::ArtistNotFound(id.to_string()))
}

/// Find an artist by name (case-sensitive exact match).
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Option<Artist>, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
         FROM artists WHERE name = ?1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete an artist by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the artist still has albums — `ON DELETE RESTRICT`).
pub async fn delete(pool: &SqlitePool, id: ArtistId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM artists WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ArtistId;
    use crate::test_support;

    fn now() -> i64 {
        test_support::now_secs()
    }

    #[tokio::test]
    async fn insert_and_query_artist() {
        let pool = test_support::test_pool().await;
        let t = now();

        let artist = insert(
            &pool,
            &NewArtist {
                name: "Radiohead".to_owned(),
                provider_id: Some("mb-123".to_owned()),
                provider: Some("musicbrainz".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert artist");

        assert_eq!(artist.name, "Radiohead");
        assert_eq!(artist.provider_id.as_deref(), Some("mb-123"));
        assert!(artist.id > ArtistId(0));

        let found = find_by_id(&pool, artist.id).await.expect("find_by_id");
        assert_eq!(found.id, artist.id);
        assert_eq!(found.name, "Radiohead");
    }

    #[tokio::test]
    async fn find_by_id_returns_not_found_for_nonexistent_id() {
        let pool = test_support::test_pool().await;

        let err = find_by_id(&pool, ArtistId(9999))
            .await
            .expect_err("should fail");
        assert!(
            matches!(&err, ModelError::ArtistNotFound(id) if id == "9999"),
            "expected ArtistNotFound(\"9999\"), got: {err}"
        );
    }

    #[tokio::test]
    async fn find_by_name_returns_artist_when_found() {
        let pool = test_support::test_pool().await;
        let t = now();

        insert(
            &pool,
            &NewArtist {
                name: "Miles Davis".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert artist");

        let found = find_by_name(&pool, "Miles Davis")
            .await
            .expect("find_by_name");
        assert!(found.is_some());
        assert_eq!(found.unwrap().name, "Miles Davis");
    }

    #[tokio::test]
    async fn find_by_name_returns_none_when_not_found() {
        let pool = test_support::test_pool().await;

        let found = find_by_name(&pool, "Nobody").await.expect("find_by_name");
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn delete_artist_succeeds_when_no_albums() {
        let pool = test_support::test_pool().await;
        let t = now();

        let artist = insert(
            &pool,
            &NewArtist {
                name: "Nirvana".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert artist");

        delete(&pool, artist.id)
            .await
            .expect("delete should succeed");

        let err = find_by_id(&pool, artist.id)
            .await
            .expect_err("should be gone");
        assert!(matches!(&err, ModelError::ArtistNotFound(_)));
    }

    #[tokio::test]
    async fn delete_nonexistent_artist_is_noop() {
        let pool = test_support::test_pool().await;
        delete(&pool, ArtistId(9999))
            .await
            .expect("delete of missing id should be Ok");
    }

    #[tokio::test]
    async fn delete_artist_with_albums_fails() {
        let pool = test_support::test_pool().await;
        let t = now();

        let artist = insert(
            &pool,
            &NewArtist {
                name: "Portishead".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert artist");

        // Insert an album under the artist.
        let _album = crate::models::album::insert(
            &pool,
            &crate::models::NewAlbum {
                artist_id: artist.id,
                title: "Dummy".to_owned(),
                year: Some(1994),
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert album");

        // Attempt to delete the artist — should fail with FK constraint.
        let err = delete(&pool, artist.id)
            .await
            .expect_err("delete should fail");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("foreign") || msg.contains("constraint"),
            "expected foreign key constraint error, got: {err}"
        );

        // The artist should still exist.
        let found = find_by_id(&pool, artist.id)
            .await
            .expect("artist still exists");
        assert_eq!(found.name, "Portishead");
    }
}
