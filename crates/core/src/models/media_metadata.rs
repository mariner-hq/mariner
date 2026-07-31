use crate::domain::ItemId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// Provider-sourced metadata for a media item.
/// One row per media item — original provider values are never overwritten;
/// manual edits go into `metadata_overrides`.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaMetadata {
    pub id: i64,
    pub media_item_id: ItemId,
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
    pub media_item_id: ItemId,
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
    pub media_item_id: ItemId,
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
    media_item_id: ItemId,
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
    let now = crate::util::now_secs()?;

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

/// Parameters for upserting provider-sourced metadata.
#[derive(Clone)]
pub struct UpsertMetadata<'a> {
    pub media_item_id: ItemId,
    pub metadata: &'a crate::metadata::ProviderMetadata,
}

/// Upsert provider-sourced metadata for a media item.
///
/// Inserts a new `media_metadata` row if none exists for the given
/// `media_item_id`, or replaces the existing row with the provider's values.
/// Never touches `metadata_overrides` — manual overrides always survive
/// a re-fetch (verified by `upsert_does_not_touch_existing_overrides`).
///
/// The `excluded` pseudo-table in the `ON CONFLICT` clause refers to the
/// values proposed for insertion, so the UPDATE branch sets every
/// provider-sourced column to the new values while leaving `created_at`
/// (unchanged) and `metadata_overrides` (separate table) intact.
pub async fn upsert_from_provider(
    pool: &SqlitePool,
    params: UpsertMetadata<'_>,
) -> Result<MediaMetadata, ModelError> {
    let now = crate::util::now_secs()?;

    sqlx::query_as::<_, MediaMetadata>(
        "INSERT INTO media_metadata \
         (media_item_id, title, year, runtime, overview, poster_url, \
          provider_id, provider, release_date, vote_average, vote_count, \
          created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
         ON CONFLICT(media_item_id) DO UPDATE SET \
         title = excluded.title, \
         year = excluded.year, \
         runtime = excluded.runtime, \
         overview = excluded.overview, \
         poster_url = excluded.poster_url, \
         provider_id = excluded.provider_id, \
         provider = excluded.provider, \
         release_date = excluded.release_date, \
         vote_average = excluded.vote_average, \
         vote_count = excluded.vote_count, \
         updated_at = excluded.updated_at \
         RETURNING id, media_item_id, title, year, runtime, overview, poster_url, \
                   provider_id, provider, release_date, vote_average, vote_count, \
                   created_at, updated_at",
    )
    .bind(params.media_item_id)
    .bind(&params.metadata.title)
    .bind(params.metadata.year)
    .bind(params.metadata.runtime)
    .bind(&params.metadata.overview)
    .bind(&params.metadata.poster_url)
    .bind(Some(&params.metadata.provider_id))
    .bind(Some(&params.metadata.provider))
    .bind(&params.metadata.release_date)
    .bind(params.metadata.vote_average)
    .bind(params.metadata.vote_count)
    .bind(now)
    .bind(now)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find media metadata by media item id, returning `None` if absent.
///
/// This is the cache-check function: callers can use it to decide whether
/// to hit a provider without treating "not found" as an error condition.
pub async fn find_optional_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Option<MediaMetadata>, ModelError> {
    sqlx::query_as::<_, MediaMetadata>(
        "SELECT id, media_item_id, title, year, runtime, overview, poster_url, \
                provider_id, provider, release_date, vote_average, vote_count, \
                created_at, updated_at \
         FROM media_metadata WHERE media_item_id = ?1",
    )
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all metadata rows for the given media item IDs in a single query.
///
/// Returns an empty `Vec` when `ids` is empty — no query is executed.
pub async fn find_by_media_item_ids(
    pool: &SqlitePool,
    ids: &[ItemId],
) -> Result<Vec<MediaMetadata>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = sqlx::QueryBuilder::new(
        "SELECT id, media_item_id, title, year, runtime, overview, poster_url, \
         provider_id, provider, release_date, vote_average, vote_count, \
         created_at, updated_at FROM media_metadata WHERE media_item_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(*id);
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<MediaMetadata>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete media metadata by media item id. Idempotent — returns `Ok(())`
/// even if no row exists.
pub async fn delete(pool: &SqlitePool, media_item_id: ItemId) -> Result<(), ModelError> {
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
    use crate::domain::ItemId;
    use crate::metadata::{ProviderMediaType, ProviderMetadata};
    use crate::models::{
        library, media_item, metadata_override, LibraryType, NewLibrary, NewMediaItem,
        NewMediaMetadata, NewMetadataOverride,
    };
    use crate::test_support;

    /// Helper: insert a library + media item and return (item_id, t).
    async fn seed_media_item(pool: &sqlx::SqlitePool) -> (ItemId, i64) {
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

        let err = find_by_media_item_id(&pool, ItemId(999))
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
                media_item_id: ItemId(999),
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

    // ── upsert_from_provider ──────────────────────────────────────────────

    #[tokio::test]
    async fn upsert_creates_new_row() {
        let pool = test_support::test_pool().await;
        let (item_id, _t) = seed_media_item(&pool).await;

        let metadata = ProviderMetadata {
            provider_id: "tmdb-550".to_owned(),
            title: "Example Title".to_owned(),
            year: Some(2010),
            media_type: ProviderMediaType::Movie,
            runtime: Some(148),
            overview: Some("A thief who steals corporate secrets".to_owned()),
            poster_url: Some("https://example.com/example_title.jpg".to_owned()),
            provider: "tmdb".to_owned(),
            release_date: Some("2010-07-16".to_owned()),
            vote_average: Some(8.4),
            vote_count: Some(35000),
        };

        let result = upsert_from_provider(
            &pool,
            UpsertMetadata {
                media_item_id: item_id,
                metadata: &metadata,
            },
        )
        .await
        .expect("upsert_from_provider should create a new row");

        assert_eq!(result.media_item_id, item_id);
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.year, Some(2010));
        assert_eq!(result.runtime, Some(148));
        assert_eq!(
            result.overview.as_deref(),
            Some("A thief who steals corporate secrets")
        );
        assert_eq!(
            result.poster_url.as_deref(),
            Some("https://example.com/example_title.jpg")
        );
        assert_eq!(result.provider_id.as_deref(), Some("tmdb-550"));
        assert_eq!(result.provider.as_deref(), Some("tmdb"));
        assert_eq!(result.release_date.as_deref(), Some("2010-07-16"));
        assert!((result.vote_average.unwrap() - 8.4).abs() < 0.01);
        assert_eq!(result.vote_count, Some(35000));

        // Verify the row is actually persisted.
        let found = find_by_media_item_id(&pool, item_id)
            .await
            .expect("should find persisted row");
        assert_eq!(found.title, "Example Title");
    }

    #[tokio::test]
    async fn upsert_replaces_existing_provider_row() {
        let pool = test_support::test_pool().await;
        let (item_id, _t) = seed_media_item(&pool).await;

        // First upsert — create the initial row.
        let first = upsert_from_provider(
            &pool,
            UpsertMetadata {
                media_item_id: item_id,
                metadata: &ProviderMetadata {
                    provider_id: "tmdb-550".to_owned(),
                    title: "Example Title".to_owned(),
                    year: Some(2010),
                    media_type: ProviderMediaType::Movie,
                    runtime: Some(148),
                    overview: Some("Original overview".to_owned()),
                    poster_url: Some("https://example.com/old.jpg".to_owned()),
                    provider: "tmdb".to_owned(),
                    release_date: Some("2010-07-16".to_owned()),
                    vote_average: Some(8.4),
                    vote_count: Some(35000),
                },
            },
        )
        .await
        .expect("first upsert should create row");

        assert_eq!(first.title, "Example Title");
        let original_id = first.id;
        let original_created_at = first.created_at;

        // Sleep so updated_at crosses the next Unix-second boundary.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        // Second upsert — replace with different provider data.
        let second = upsert_from_provider(
            &pool,
            UpsertMetadata {
                media_item_id: item_id,
                metadata: &ProviderMetadata {
                    provider_id: "tvdb-999".to_owned(),
                    title: "Example Title (Revisited)".to_owned(),
                    year: Some(2011),
                    media_type: ProviderMediaType::Movie,
                    runtime: Some(150),
                    overview: Some("Replaced overview".to_owned()),
                    poster_url: Some("https://example.com/new.jpg".to_owned()),
                    provider: "tvdb".to_owned(),
                    release_date: Some("2011-08-01".to_owned()),
                    vote_average: Some(7.9),
                    vote_count: Some(12000),
                },
            },
        )
        .await
        .expect("second upsert should replace existing row");

        assert_eq!(
            second.id, original_id,
            "id should remain stable across upsert"
        );
        assert_eq!(
            second.created_at, original_created_at,
            "created_at should not change on update"
        );
        assert!(
            second.updated_at > first.updated_at,
            "updated_at should be bumped on replacement"
        );
        assert_eq!(second.title, "Example Title (Revisited)");
        assert_eq!(second.year, Some(2011));
        assert_eq!(second.runtime, Some(150));
        assert_eq!(second.overview.as_deref(), Some("Replaced overview"));
        assert_eq!(
            second.poster_url.as_deref(),
            Some("https://example.com/new.jpg")
        );
        assert_eq!(second.provider_id.as_deref(), Some("tvdb-999"));
        assert_eq!(second.provider.as_deref(), Some("tvdb"));
        assert_eq!(second.release_date.as_deref(), Some("2011-08-01"));
        assert!((second.vote_average.unwrap() - 7.9).abs() < 0.01);
        assert_eq!(second.vote_count, Some(12000));
    }

    #[tokio::test]
    async fn upsert_does_not_touch_existing_overrides() {
        let pool = test_support::test_pool().await;
        let (item_id, _t) = seed_media_item(&pool).await;

        // Step 1: Upsert provider metadata.
        upsert_from_provider(
            &pool,
            UpsertMetadata {
                media_item_id: item_id,
                metadata: &ProviderMetadata {
                    provider_id: "tmdb-550".to_owned(),
                    title: "Example Title".to_owned(),
                    year: Some(2010),
                    media_type: ProviderMediaType::Movie,
                    runtime: Some(148),
                    overview: Some("Original overview".to_owned()),
                    poster_url: Some("https://example.com/poster.jpg".to_owned()),
                    provider: "tmdb".to_owned(),
                    release_date: Some("2010-07-16".to_owned()),
                    vote_average: Some(8.4),
                    vote_count: Some(35000),
                },
            },
        )
        .await
        .expect("first upsert should succeed");

        // Step 2: Add a manual override (simulates a user editing the title).
        let override_t = test_support::now_secs();
        metadata_override::insert(
            &pool,
            &NewMetadataOverride {
                media_item_id: item_id,
                field_name: "title".to_owned(),
                override_value: "User's Custom Title".to_owned(),
                created_at: override_t,
                updated_at: override_t,
            },
        )
        .await
        .expect("insert override");

        // Step 3: Re-upsert with completely different provider data.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        upsert_from_provider(
            &pool,
            UpsertMetadata {
                media_item_id: item_id,
                metadata: &ProviderMetadata {
                    provider_id: "tvdb-999".to_owned(),
                    title: "Example Title (Re-fetched)".to_owned(),
                    year: Some(2011),
                    media_type: ProviderMediaType::Movie,
                    runtime: Some(150),
                    overview: Some("Re-fetched overview".to_owned()),
                    poster_url: Some("https://example.com/new.jpg".to_owned()),
                    provider: "tvdb".to_owned(),
                    release_date: Some("2011-08-01".to_owned()),
                    vote_average: Some(7.9),
                    vote_count: Some(12000),
                },
            },
        )
        .await
        .expect("second upsert should succeed");

        // Step 4: Verify the override survived untouched.
        let overrides = metadata_override::find_by_media_item_id(&pool, item_id)
            .await
            .expect("find overrides should succeed");

        assert_eq!(
            overrides.len(),
            1,
            "override should still exist after provider re-fetch"
        );
        assert_eq!(overrides[0].field_name, "title");
        assert_eq!(
            overrides[0].override_value, "User's Custom Title",
            "override value must survive provider re-fetch intact"
        );
        assert_eq!(
            overrides[0].created_at, override_t,
            "override created_at must not change"
        );

        // Also verify the provider row was updated.
        let meta = find_by_media_item_id(&pool, item_id)
            .await
            .expect("metadata should exist after re-upsert");
        assert_eq!(
            meta.title, "Example Title (Re-fetched)",
            "provider title should reflect latest fetch"
        );
    }

    // ── find_optional_by_media_item_id ────────────────────────────────────

    #[tokio::test]
    async fn find_optional_by_media_item_id_returns_none_when_absent() {
        let pool = test_support::test_pool().await;

        let result = find_optional_by_media_item_id(&pool, ItemId(999))
            .await
            .expect("find_optional should not error on absent id");

        assert!(result.is_none(), "expected None for nonexistent media item");
    }

    #[tokio::test]
    async fn find_optional_by_media_item_id_returns_some_when_present() {
        let pool = test_support::test_pool().await;
        let (item_id, t) = seed_media_item(&pool).await;

        // Insert metadata directly.
        insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: item_id,
                title: "Found".to_owned(),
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

        let result = find_optional_by_media_item_id(&pool, item_id)
            .await
            .expect("find_optional should succeed");

        assert!(result.is_some(), "expected Some for existing metadata");
        assert_eq!(result.unwrap().title, "Found");
    }

    #[tokio::test]
    async fn delete_nonexistent_returns_ok() {
        let pool = test_support::test_pool().await;

        // Should not error even though no row exists.
        delete(&pool, ItemId(999))
            .await
            .expect("delete on nonexistent id should return Ok");
    }
}
