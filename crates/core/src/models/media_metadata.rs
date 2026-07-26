use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// Provider-sourced metadata for a media item.
/// One row per media item — original provider values are never overwritten;
/// manual edits go into `metadata_overrides`.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaMetadata {
    pub id: i64,
    pub media_item_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new metadata row.
#[derive(Debug, Clone)]
pub struct NewMediaMetadata {
    pub media_item_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields that can be updated on an existing metadata row.
#[derive(Debug, Clone)]
pub struct UpdateMediaMetadata {
    pub media_item_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
}

/// Insert a new media metadata row and return the full row with its generated id.
pub async fn insert(
    pool: &SqlitePool,
    new: &NewMediaMetadata,
) -> Result<MediaMetadata, ModelError> {
    sqlx::query_as::<_, MediaMetadata>(
        "INSERT INTO media_metadata \
         (media_item_id, title, year, runtime, overview, poster_url, \
          provider_id, provider, release_date, vote_average, vote_count, \
          created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
         RETURNING id, media_item_id, title, year, runtime, overview, poster_url, \
                   provider_id, provider, release_date, vote_average, vote_count, \
                   created_at, updated_at",
    )
    .bind(new.media_item_id)
    .bind(&new.title)
    .bind(new.year)
    .bind(new.runtime)
    .bind(&new.overview)
    .bind(&new.poster_url)
    .bind(&new.provider_id)
    .bind(&new.provider)
    .bind(&new.release_date)
    .bind(new.vote_average)
    .bind(new.vote_count)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find media metadata by the associated media item id.
pub async fn find_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: i64,
) -> Result<MediaMetadata, ModelError> {
    sqlx::query_as::<_, MediaMetadata>(
        "SELECT id, media_item_id, title, year, runtime, overview, poster_url, \
                provider_id, provider, release_date, vote_average, vote_count, \
                created_at, updated_at \
         FROM media_metadata WHERE media_item_id = ?1",
    )
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaMetadataNotFound(media_item_id.to_string()))
}

/// Update all metadata fields for a media item and return the updated row.
/// Returns `MediaMetadataNotFound` if no row exists for the given media_item_id.
pub async fn update(
    pool: &SqlitePool,
    fields: &UpdateMediaMetadata,
) -> Result<MediaMetadata, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result = sqlx::query(
        "UPDATE media_metadata SET \
         title = ?1, year = ?2, runtime = ?3, overview = ?4, poster_url = ?5, \
         provider_id = ?6, provider = ?7, release_date = ?8, vote_average = ?9, \
         vote_count = ?10, updated_at = ?11 \
         WHERE media_item_id = ?12",
    )
    .bind(&fields.title)
    .bind(fields.year)
    .bind(fields.runtime)
    .bind(&fields.overview)
    .bind(&fields.poster_url)
    .bind(&fields.provider_id)
    .bind(&fields.provider)
    .bind(&fields.release_date)
    .bind(fields.vote_average)
    .bind(fields.vote_count)
    .bind(now)
    .bind(fields.media_item_id)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaMetadataNotFound(
            fields.media_item_id.to_string(),
        ));
    }

    find_by_media_item_id(pool, fields.media_item_id).await
}

/// Delete media metadata by media item id. Idempotent — returns `Ok(())`
/// even if no row exists.
pub async fn delete(pool: &SqlitePool, media_item_id: i64) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM media_metadata WHERE media_item_id = ?1")
        .bind(media_item_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        library, media_item, LibraryType, NewLibrary, NewMediaItem, NewMediaMetadata,
    };
    use crate::test_support;

    /// Helper: insert a library + media item and return (item_id, t).
    async fn seed_media_item(pool: &sqlx::SqlitePool) -> (i64, i64) {
        let t = test_support::now_secs();

        let lib = library::insert(
            pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let item = media_item::insert(
            pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/movies/test.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        (item.id, t)
    }

    // ── insert ──────────────────────────────────────────────────────────────

    #[tokio::test]
    async fn insert_and_find_metadata_by_media_item_id() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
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

        let item = media_item::insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/movies/test.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        let _meta = insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: item.id,
                title: "Original Title".to_owned(),
                year: Some(2020),
                runtime: Some(7200),
                overview: Some("Original overview".to_owned()),
                poster_url: Some("https://example.com/poster.jpg".to_owned()),
                provider_id: Some("ext-123".to_owned()),
                provider: Some("tmdb".to_owned()),
                release_date: Some("2020-06-15".to_owned()),
                vote_average: Some(7.5),
                vote_count: Some(1200),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert metadata");

        let found = find_by_media_item_id(&pool, item.id)
            .await
            .expect("find metadata");

        assert_eq!(found.title, "Original Title");
        assert_eq!(found.year, Some(2020));
        assert_eq!(found.runtime, Some(7200));
        assert_eq!(found.overview, Some("Original overview".to_owned()));
        assert_eq!(
            found.poster_url,
            Some("https://example.com/poster.jpg".to_owned())
        );
        assert_eq!(found.provider_id, Some("ext-123".to_owned()));
        assert_eq!(found.provider, Some("tmdb".to_owned()));
        assert_eq!(found.release_date, Some("2020-06-15".to_owned()));
        assert!((found.vote_average.unwrap() - 7.5).abs() < 0.01);
        assert_eq!(found.vote_count, Some(1200));
    }

    #[tokio::test]
    async fn insert_minimal_fields() {
        let pool = test_support::test_pool().await;
        let (item_id, t) = seed_media_item(&pool).await;

        let meta = insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: item_id,
                title: "Minimal".to_owned(),
                year: None,
                runtime: None,
                overview: None,
                poster_url: None,
                provider_id: None,
                provider: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert metadata");

        assert_eq!(meta.title, "Minimal");
        assert_eq!(meta.year, None);
        assert_eq!(meta.runtime, None);
        assert_eq!(meta.overview, None);
        assert_eq!(meta.poster_url, None);
        assert_eq!(meta.provider_id, None);
        assert_eq!(meta.provider, None);
        assert_eq!(meta.release_date, None);
        assert_eq!(meta.vote_average, None);
        assert_eq!(meta.vote_count, None);
    }

    // ── find_by_media_item_id ───────────────────────────────────────────────

    #[tokio::test]
    async fn find_by_media_item_id_nonexistent_returns_not_found() {
        let pool = test_support::test_pool().await;

        let err = find_by_media_item_id(&pool, 999)
            .await
            .expect_err("should return error for nonexistent id");

        assert!(matches!(err, ModelError::MediaMetadataNotFound(_)));
    }

    // ── update ──────────────────────────────────────────────────────────────

    #[tokio::test]
    async fn update_changes_title_and_year_and_bumps_updated_at() {
        let pool = test_support::test_pool().await;
        let (item_id, t) = seed_media_item(&pool).await;

        // Insert initial metadata.
        let original = insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: item_id,
                title: "Old Title".to_owned(),
                year: Some(2020),
                runtime: Some(7200),
                overview: Some("Old overview".to_owned()),
                poster_url: Some("https://example.com/old.jpg".to_owned()),
                provider_id: Some("ext-999".to_owned()),
                provider: Some("tmdb".to_owned()),
                release_date: Some("2020-01-01".to_owned()),
                vote_average: Some(6.0),
                vote_count: Some(500),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert initial metadata");

        // Sleep so updated_at crosses the next Unix-second boundary.
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;

        let updated = update(
            &pool,
            &UpdateMediaMetadata {
                media_item_id: item_id,
                title: "New Title".to_owned(),
                year: Some(2022),
                runtime: original.runtime,
                overview: Some("New overview".to_owned()),
                poster_url: Some("https://example.com/new.jpg".to_owned()),
                provider_id: Some("ext-456".to_owned()),
                provider: Some("tvdb".to_owned()),
                release_date: Some("2022-05-20".to_owned()),
                vote_average: Some(8.0),
                vote_count: Some(3000),
            },
        )
        .await
        .expect("update metadata");

        assert_eq!(updated.title, "New Title");
        assert_eq!(updated.year, Some(2022));
        assert_eq!(updated.runtime, original.runtime);
        assert_eq!(updated.overview, Some("New overview".to_owned()));
        assert_eq!(
            updated.poster_url,
            Some("https://example.com/new.jpg".to_owned())
        );
        assert_eq!(updated.provider_id, Some("ext-456".to_owned()));
        assert_eq!(updated.provider, Some("tvdb".to_owned()));
        assert_eq!(updated.release_date, Some("2022-05-20".to_owned()));
        assert!((updated.vote_average.unwrap() - 8.0).abs() < 0.01);
        assert_eq!(updated.vote_count, Some(3000));
        assert!(
            updated.updated_at > original.updated_at,
            "updated_at should be bumped"
        );
    }

    /// Updating only the title leaves all other fields unchanged.
    #[tokio::test]
    async fn update_partial_fields_preserve_unchanged_values() {
        let pool = test_support::test_pool().await;
        let (item_id, _t) = seed_media_item(&pool).await;
        let t = test_support::now_secs();

        let original = insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: item_id,
                title: "Original".to_owned(),
                year: Some(1999),
                runtime: Some(5400),
                overview: Some("Original overview".to_owned()),
                poster_url: Some("https://example.com/poster.jpg".to_owned()),
                provider_id: Some("ext-111".to_owned()),
                provider: Some("tmdb".to_owned()),
                release_date: Some("1999-03-31".to_owned()),
                vote_average: Some(8.7),
                vote_count: Some(2000),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert initial metadata");

        // Only change the title — all other values must survive.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        let updated = update(
            &pool,
            &UpdateMediaMetadata {
                media_item_id: item_id,
                title: "Updated Only Title".to_owned(),
                year: original.year,
                runtime: original.runtime,
                overview: original.overview.clone(),
                poster_url: original.poster_url.clone(),
                provider_id: original.provider_id.clone(),
                provider: original.provider.clone(),
                release_date: original.release_date.clone(),
                vote_average: original.vote_average,
                vote_count: original.vote_count,
            },
        )
        .await
        .expect("update only title");

        assert_eq!(updated.title, "Updated Only Title", "title should change");
        assert_eq!(updated.year, original.year, "year should be preserved");
        assert_eq!(
            updated.runtime, original.runtime,
            "runtime should be preserved"
        );
        assert_eq!(
            updated.overview, original.overview,
            "overview should be preserved"
        );
        assert_eq!(
            updated.poster_url, original.poster_url,
            "poster_url should be preserved"
        );
        assert_eq!(
            updated.provider_id, original.provider_id,
            "provider_id should be preserved"
        );
        assert_eq!(
            updated.provider, original.provider,
            "provider should be preserved"
        );
        assert_eq!(
            updated.release_date, original.release_date,
            "release_date should be preserved"
        );
        assert_eq!(
            updated.vote_average, original.vote_average,
            "vote_average should be preserved"
        );
        assert_eq!(
            updated.vote_count, original.vote_count,
            "vote_count should be preserved"
        );
    }

    #[tokio::test]
    async fn update_nonexistent_returns_not_found() {
        let pool = test_support::test_pool().await;

        let err = update(
            &pool,
            &UpdateMediaMetadata {
                media_item_id: 999,
                title: "No Title".to_owned(),
                year: None,
                runtime: None,
                overview: None,
                poster_url: None,
                provider_id: None,
                provider: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
            },
        )
        .await
        .expect_err("should return error for nonexistent media_item_id");

        assert!(matches!(err, ModelError::MediaMetadataNotFound(_)));
    }

    // ── delete ──────────────────────────────────────────────────────────────

    #[tokio::test]
    async fn delete_removes_metadata_then_find_returns_not_found() {
        let pool = test_support::test_pool().await;
        let (item_id, t) = seed_media_item(&pool).await;

        insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: item_id,
                title: "To Delete".to_owned(),
                year: None,
                runtime: None,
                overview: None,
                poster_url: None,
                provider_id: None,
                provider: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert metadata");

        delete(&pool, item_id).await.expect("delete metadata");

        let err = find_by_media_item_id(&pool, item_id)
            .await
            .expect_err("metadata should be gone");

        assert!(matches!(err, ModelError::MediaMetadataNotFound(_)));
    }

    #[tokio::test]
    async fn delete_nonexistent_returns_ok() {
        let pool = test_support::test_pool().await;

        // Should not error even though no row exists.
        delete(&pool, 999)
            .await
            .expect("delete on nonexistent id should return Ok");
    }
}
