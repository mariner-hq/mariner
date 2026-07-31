use crate::domain::{AlbumId, ArtistId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// An album belonging to an artist.
/// Links to an artist via `artist_id`. Albums are populated by the enrichment
/// pipeline (MAR-024), not by the scanner.
///
/// **Known simplification:** No disc-number support in v1. Multi-disc albums
/// with colliding track numbers (e.g. two discs each with "track 1") are not
/// handled — revisit if it matters in practice.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Album {
    pub id: AlbumId,
    pub artist_id: ArtistId,
    pub title: String,
    pub year: Option<i64>,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new album row.
#[derive(Debug, Clone)]
pub struct NewAlbum {
    pub artist_id: ArtistId,
    pub title: String,
    pub year: Option<i64>,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Insert a new album and return the full row with its generated id.
///
/// Validates that the referenced artist exists before inserting, so callers
/// get a typed `ArtistNotFound` instead of an opaque FK constraint error.
pub async fn insert(pool: &SqlitePool, new: &NewAlbum) -> Result<Album, ModelError> {
    // Pre-validate that the artist exists — produces ArtistNotFound,
    // not a raw DatabaseError("FOREIGN KEY constraint failed").
    crate::models::artist::find_by_id(pool, new.artist_id).await?;

    sqlx::query_as::<_, Album>(
        "INSERT INTO albums (artist_id, title, year, provider_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         RETURNING id, artist_id, title, year, provider_id, created_at, updated_at",
    )
    .bind(new.artist_id)
    .bind(&new.title)
    .bind(new.year)
    .bind(&new.provider_id)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an album by its id.
pub async fn find_by_id(pool: &SqlitePool, id: AlbumId) -> Result<Album, ModelError> {
    sqlx::query_as::<_, Album>(
        "SELECT id, artist_id, title, year, provider_id, created_at, updated_at \
         FROM albums WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::AlbumNotFound(id.to_string()))
}

/// Find all albums belonging to an artist, ordered by year then title.
pub async fn find_by_artist_id(
    pool: &SqlitePool,
    artist_id: ArtistId,
) -> Result<Vec<Album>, ModelError> {
    sqlx::query_as::<_, Album>(
        "SELECT id, artist_id, title, year, provider_id, created_at, updated_at \
         FROM albums WHERE artist_id = ?1 ORDER BY year, title",
    )
    .bind(artist_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete an album by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the album still has linked media_items — `ON DELETE RESTRICT`).
pub async fn delete(pool: &SqlitePool, id: AlbumId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM albums WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{AlbumId, ArtistId};
    use crate::models::{artist, NewArtist};
    use crate::test_support;

    fn now() -> i64 {
        test_support::now_secs()
    }

    async fn seed_artist(pool: &sqlx::SqlitePool) -> ArtistId {
        let a = artist::insert(
            pool,
            &NewArtist {
                name: "Radiohead".to_owned(),
                provider_id: None,
                provider: None,
                created_at: now(),
                updated_at: now(),
            },
        )
        .await
        .expect("seed artist");
        a.id
    }

    #[tokio::test]
    async fn insert_and_query_album() {
        let pool = test_support::test_pool().await;
        let t = now();
        let artist_id = seed_artist(&pool).await;

        let album = insert(
            &pool,
            &NewAlbum {
                artist_id,
                title: "OK Computer".to_owned(),
                year: Some(1997),
                provider_id: Some("mb-456".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert album");

        assert_eq!(album.artist_id, artist_id);
        assert_eq!(album.title, "OK Computer");
        assert_eq!(album.year, Some(1997));
        assert!(album.id > AlbumId(0));

        let found = find_by_id(&pool, album.id).await.expect("find_by_id");
        assert_eq!(found.id, album.id);
        assert_eq!(found.title, "OK Computer");
    }

    #[tokio::test]
    async fn find_by_id_returns_not_found_for_nonexistent_id() {
        let pool = test_support::test_pool().await;

        let err = find_by_id(&pool, AlbumId(9999))
            .await
            .expect_err("should fail");
        assert!(
            matches!(&err, ModelError::AlbumNotFound(id) if id == "9999"),
            "expected AlbumNotFound(\"9999\"), got: {err}"
        );
    }

    #[tokio::test]
    async fn find_by_artist_id_returns_albums_ordered() {
        let pool = test_support::test_pool().await;
        let t = now();
        let artist_id = seed_artist(&pool).await;

        insert(
            &pool,
            &NewAlbum {
                artist_id,
                title: "In Rainbows".to_owned(),
                year: Some(2007),
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("album 2007");

        insert(
            &pool,
            &NewAlbum {
                artist_id,
                title: "Kid A".to_owned(),
                year: Some(2000),
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("album 2000");

        let albums = find_by_artist_id(&pool, artist_id)
            .await
            .expect("find_by_artist_id");
        assert_eq!(albums.len(), 2);
        assert_eq!(albums[0].title, "Kid A"); // ordered by year (2000)
        assert_eq!(albums[1].title, "In Rainbows"); // then 2007
    }

    #[tokio::test]
    async fn find_by_artist_id_returns_empty_when_none() {
        let pool = test_support::test_pool().await;
        let artist_id = seed_artist(&pool).await;

        let albums = find_by_artist_id(&pool, artist_id)
            .await
            .expect("find_by_artist_id");
        assert!(albums.is_empty());
    }

    #[tokio::test]
    async fn delete_album_succeeds_when_no_media_items() {
        let pool = test_support::test_pool().await;
        let t = now();
        let artist_id = seed_artist(&pool).await;

        let album = insert(
            &pool,
            &NewAlbum {
                artist_id,
                title: "The Bends".to_owned(),
                year: Some(1995),
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert album");

        delete(&pool, album.id)
            .await
            .expect("delete should succeed");

        let err = find_by_id(&pool, album.id)
            .await
            .expect_err("should be gone");
        assert!(matches!(&err, ModelError::AlbumNotFound(_)));
    }

    #[tokio::test]
    async fn delete_nonexistent_album_is_noop() {
        let pool = test_support::test_pool().await;
        delete(&pool, AlbumId(9999))
            .await
            .expect("delete of missing id should be Ok");
    }

    #[tokio::test]
    async fn delete_album_with_linked_media_items_fails() {
        let pool = test_support::test_pool().await;
        let t = now();
        let artist_id = seed_artist(&pool).await;

        // Seed a library for the media item.
        let lib = crate::models::library::insert(
            &pool,
            &crate::models::NewLibrary {
                name: "Music".to_owned(),
                r#type: crate::models::LibraryType::Music,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library");

        let album = insert(
            &pool,
            &NewAlbum {
                artist_id,
                title: "Kid A".to_owned(),
                year: Some(2000),
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert album");

        // Link a media item to the album.
        let _item = crate::models::media_item::insert(
            &pool,
            &crate::models::NewMediaItem {
                library_id: lib.id,
                path: "/music/kid_a/01_everything_in_its_right_place.flac".to_owned(),
                size: 50_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
                season_id: None,
                episode_number: None,
                album_id: Some(album.id),
                track_number: Some(1),
            },
        )
        .await
        .expect("insert media item");

        // Attempt to delete the album — should fail with FK constraint.
        let err = delete(&pool, album.id)
            .await
            .expect_err("delete should fail");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("foreign") || msg.contains("constraint"),
            "expected foreign key constraint error, got: {err}"
        );

        // The album should still exist.
        let found = find_by_id(&pool, album.id)
            .await
            .expect("album still exists");
        assert_eq!(found.title, "Kid A");
    }
}
