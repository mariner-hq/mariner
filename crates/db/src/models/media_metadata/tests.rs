use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;

use super::*;
use crate::models::{
    LibraryType, NewMediaItem, NewMediaMetadata, NewMetadataOverride, media_item, metadata_override,
};
use crate::test_support;
use crate::{ItemId, MediaMetadataId};
use mariner_types::providers::{ProviderMediaType, ProviderMetadata};

/// Helper: insert a library + media item and return (item_id, t).
async fn seed_media_item(handle: &WriteActorHandle) -> (ItemId, i64) {
    let lib = test_support::seed_library(handle, "Movies", LibraryType::Movie, "").await;
    let t = lib.created_at;

    let item = test_support::seed_media_item_with(
        handle,
        &lib.id,
        "/movies/test.mkv",
        test_support::SeedMediaItemOptions {
            size: 1_000_000_000,
            mtime: t,
            created_at: t,
            updated_at: t,
            ..Default::default()
        },
    )
    .await;

    (item.id, t)
}

#[tokio::test]
async fn insert_and_find_metadata_by_media_item_id() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let t = lib.created_at;

    let item = media_item::insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/test.mkv".to_owned())
            .size(1_000_000_000)
            .mtime(t)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert media item");

    let _meta = test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title("Original Title".to_owned())
            .year(Some(2020))
            .runtime(Some(7200))
            .overview(Some("Original overview".to_owned()))
            .poster_url(Some("https://example.com/poster.jpg".to_owned()))
            .provider_id(Some("ext-123".to_owned()))
            .provider(Some("tmdb".to_owned()))
            .release_date(Some("2020-06-15".to_owned()))
            .vote_average(Some(7.5))
            .vote_count(Some(1200))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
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
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let (item_id, t) = seed_media_item(&db.handle).await;

    let meta = test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id)
            .title("Minimal".to_owned())
            .year(None)
            .runtime(None)
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(None)
            .vote_count(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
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

#[tokio::test]
async fn find_by_media_item_id_nonexistent_returns_not_found() {
    let pool = test_support::test_pool().await;

    let err = find_by_media_item_id(&pool, ItemId::new())
        .await
        .expect_err("should return error for nonexistent id");

    assert!(matches!(err, ModelError::MediaMetadataNotFound(_)));
}

#[tokio::test]
async fn update_changes_title_and_year_and_bumps_updated_at() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (item_id, t) = seed_media_item(&db.handle).await;

    let original = test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("Old Title".to_owned())
            .year(Some(2020))
            .runtime(Some(7200))
            .overview(Some("Old overview".to_owned()))
            .poster_url(Some("https://example.com/old.jpg".to_owned()))
            .provider_id(Some("ext-999".to_owned()))
            .provider(Some("tmdb".to_owned()))
            .release_date(Some("2020-01-01".to_owned()))
            .vote_average(Some(6.0))
            .vote_count(Some(500))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert initial metadata");

    // Sleep so updated_at crosses the next Unix-second boundary.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    let updated = test_support::update_media_metadata(
        &db.handle,
        &pool,
        &UpdateMediaMetadata {
            media_item_id: item_id,
            title: "New Title".to_owned(),
            year: Some(2022),
            runtime: original.runtime,
            overview: Some("New overview".to_owned()),
            poster_url: Some("https://example.com/new.jpg".to_owned()),
            backdrop_url: None,
            provider_id: Some("ext-456".to_owned()),
            provider: Some("tvdb".to_owned()),
            release_date: Some("2022-05-20".to_owned()),
            vote_average: Some(8.0),
            vote_count: Some(3000),
            content_rating: original.content_rating,
            needs_review: false,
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
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (item_id, _t) = seed_media_item(&db.handle).await;
    let t = test_support::now_secs();

    let original = test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("Original".to_owned())
            .year(Some(1999))
            .runtime(Some(5400))
            .overview(Some("Original overview".to_owned()))
            .poster_url(Some("https://example.com/poster.jpg".to_owned()))
            .provider_id(Some("ext-111".to_owned()))
            .provider(Some("tmdb".to_owned()))
            .release_date(Some("1999-03-31".to_owned()))
            .vote_average(Some(8.7))
            .vote_count(Some(2000))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert initial metadata");

    // Only change the title — all other values must survive.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    let updated = test_support::update_media_metadata(
        &db.handle,
        &pool,
        &UpdateMediaMetadata {
            media_item_id: item_id,
            title: "Updated Only Title".to_owned(),
            year: original.year,
            runtime: original.runtime,
            overview: original.overview.clone(),
            poster_url: original.poster_url.clone(),
            backdrop_url: original.backdrop_url.clone(),
            provider_id: original.provider_id.clone(),
            provider: original.provider.clone(),
            release_date: original.release_date.clone(),
            vote_average: original.vote_average,
            vote_count: original.vote_count,
            content_rating: original.content_rating.clone(),
            needs_review: false,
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
    assert_eq!(
        updated.content_rating, original.content_rating,
        "content_rating should be preserved"
    );
}

#[tokio::test]
async fn update_nonexistent_returns_not_found() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    let err = test_support::update_media_metadata(
        &db.handle,
        &pool,
        &UpdateMediaMetadata {
            media_item_id: ItemId::new(),
            title: "No Title".to_owned(),
            year: None,
            runtime: None,
            overview: None,
            poster_url: None,
            backdrop_url: None,
            provider_id: None,
            provider: None,
            release_date: None,
            vote_average: None,
            vote_count: None,
            content_rating: None,
            needs_review: false,
        },
    )
    .await
    .expect_err("should return error for nonexistent media_item_id");

    assert!(matches!(err, ModelError::MediaMetadataNotFound(_)));
}

#[tokio::test]
async fn insert_with_content_rating_round_trips() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (item_id, t) = seed_media_item(&db.handle).await;

    let meta = test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("Rated Movie".to_owned())
            .content_rating(Some("PG-13".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    assert_eq!(meta.content_rating.as_deref(), Some("PG-13"));

    let found = find_by_media_item_id(&pool, item_id)
        .await
        .expect("find metadata");
    assert_eq!(found.content_rating.as_deref(), Some("PG-13"));
}

#[tokio::test]
async fn insert_without_content_rating_stores_null() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (item_id, t) = seed_media_item(&db.handle).await;

    let meta = test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("Unrated Movie".to_owned())
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    assert_eq!(
        meta.content_rating, None,
        "unset rating must round-trip as NULL"
    );

    let found = find_by_media_item_id(&pool, item_id)
        .await
        .expect("find metadata");
    assert_eq!(found.content_rating, None, "re-read row must still be NULL");
}

#[tokio::test]
async fn update_carries_content_rating() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (item_id, t) = seed_media_item(&db.handle).await;

    let original = test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("Before".to_owned())
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    let updated = test_support::update_media_metadata(
        &db.handle,
        &pool,
        &UpdateMediaMetadata {
            media_item_id: item_id.clone(),
            title: original.title.clone(),
            year: original.year,
            runtime: original.runtime,
            overview: original.overview.clone(),
            poster_url: original.poster_url.clone(),
            backdrop_url: original.backdrop_url.clone(),
            provider_id: original.provider_id.clone(),
            provider: original.provider.clone(),
            release_date: original.release_date.clone(),
            vote_average: original.vote_average,
            vote_count: original.vote_count,
            content_rating: Some("TV-MA".to_owned()),
            needs_review: false,
        },
    )
    .await
    .expect("update metadata");

    assert_eq!(updated.content_rating.as_deref(), Some("TV-MA"));

    let found = find_by_media_item_id(&pool, item_id)
        .await
        .expect("find metadata");
    assert_eq!(found.content_rating.as_deref(), Some("TV-MA"));
}

#[tokio::test]
async fn delete_removes_metadata_then_find_returns_not_found() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (item_id, t) = seed_media_item(&db.handle).await;

    test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("To Delete".to_owned())
            .year(None)
            .runtime(None)
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(None)
            .vote_count(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    delete(&db.handle, item_id.clone())
        .await
        .expect("delete metadata");

    let err = find_by_media_item_id(&pool, item_id)
        .await
        .expect_err("metadata should be gone");

    assert!(matches!(err, ModelError::MediaMetadataNotFound(_)));
}

#[tokio::test]
async fn upsert_creates_new_row() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (item_id, _t) = seed_media_item(&db.handle).await;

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
        content_rating: Some("PG-13".to_owned()),
        genres: vec![],
        cast: vec![],
        crew: vec![],
        seasons: vec![],
        artist_credits: vec![],
        ..Default::default()
    };

    let result = test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            needs_review: false,
            media_item_id: item_id.clone(),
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
    assert_eq!(result.content_rating.as_deref(), Some("PG-13"));

    let found = find_by_media_item_id(&pool, item_id)
        .await
        .expect("should find persisted row");
    assert_eq!(found.title, "Example Title");
}

#[tokio::test]
async fn upsert_replaces_existing_provider_row() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let (item_id, _t) = seed_media_item(&db.handle).await;

    let first = test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            needs_review: false,
            media_item_id: item_id.clone(),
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
                content_rating: Some("PG-13".to_owned()),
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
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

    let second = test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            needs_review: false,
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
                content_rating: Some("R".to_owned()),
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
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
    assert_eq!(second.content_rating.as_deref(), Some("R"));
}

#[tokio::test]
async fn upsert_writes_and_replaces_content_rating() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let (item_id, _t) = seed_media_item(&db.handle).await;

    let first = test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            needs_review: false,
            media_item_id: item_id.clone(),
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
                content_rating: Some("PG-13".to_owned()),
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
            },
        },
    )
    .await
    .expect("first upsert should create row");

    assert_eq!(first.content_rating.as_deref(), Some("PG-13"));

    // Re-upsert with a different rating — the stored value is replaced.
    let second = test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            needs_review: false,
            media_item_id: item_id.clone(),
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
                content_rating: Some("R".to_owned()),
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
            },
        },
    )
    .await
    .expect("second upsert should replace row");

    assert_eq!(second.content_rating.as_deref(), Some("R"));

    // A provider that returns no rating clears the stored value — same
    // convention as vote_average/vote_count (provider values are authoritative).
    let third = test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            needs_review: false,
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
                content_rating: None,
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
            },
        },
    )
    .await
    .expect("third upsert should replace row");

    assert_eq!(
        third.content_rating, None,
        "no rating in provider clears the column"
    );
}

#[tokio::test]
async fn upsert_does_not_touch_existing_overrides() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let (item_id, _t) = seed_media_item(&db.handle).await;

    test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            needs_review: false,
            media_item_id: item_id.clone(),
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
                content_rating: Some("PG-13".to_owned()),
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
            },
        },
    )
    .await
    .expect("first upsert should succeed");

    let override_t = test_support::now_secs();
    metadata_override::insert(
        &handle,
        &NewMetadataOverride {
            media_item_id: item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "User's Custom Title".to_owned(),
            created_at: override_t,
            updated_at: override_t,
        },
    )
    .await
    .expect("insert override");

    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            needs_review: false,
            media_item_id: item_id.clone(),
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
                content_rating: Some("R".to_owned()),
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
            },
        },
    )
    .await
    .expect("second upsert should succeed");

    let overrides = metadata_override::find_by_media_item_id(&pool, item_id.clone())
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

    let meta = find_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("metadata should exist after re-upsert");
    assert_eq!(
        meta.title, "Example Title (Re-fetched)",
        "provider title should reflect latest fetch"
    );
}

#[tokio::test]
async fn find_optional_by_media_item_id_returns_none_when_absent() {
    let pool = test_support::test_pool().await;

    let result = find_optional_by_media_item_id(&pool, ItemId::new())
        .await
        .expect("find_optional should not error on absent id");

    assert!(result.is_none(), "expected None for nonexistent media item");
}

#[tokio::test]
async fn find_optional_by_media_item_id_returns_some_when_present() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let (item_id, t) = seed_media_item(&db.handle).await;

    test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("Found".to_owned())
            .year(None)
            .runtime(None)
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(None)
            .vote_count(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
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
    let db = test_support::test_db().await;

    // Should not error even though no row exists.
    delete(&db.handle, ItemId::new())
        .await
        .expect("delete on nonexistent id should return Ok");
}

#[tokio::test]
async fn upsert_fallback_title_inserts_and_refreshes_a_fallback_row() {
    let db = test_support::test_db().await;
    let (item_id, _t) = seed_media_item(&db.handle).await;

    let wrote = upsert_fallback_title(
        &db.handle,
        item_id.clone(),
        "First Fallback".to_owned(),
        false,
    )
    .await
    .expect("insert fallback");
    assert!(wrote, "an absent row takes the fallback");
    let meta = find_by_media_item_id(&db.pool, item_id.clone())
        .await
        .expect("find fallback");
    assert_eq!(meta.title, "First Fallback");
    assert_eq!(meta.provider.as_deref(), Some("fallback"));

    let wrote = upsert_fallback_title(
        &db.handle,
        item_id.clone(),
        "Second Fallback".to_owned(),
        true,
    )
    .await
    .expect("refresh fallback");
    assert!(wrote, "an existing fallback row is refreshed");
    let meta = find_by_media_item_id(&db.pool, item_id)
        .await
        .expect("find refreshed fallback");
    assert_eq!(meta.title, "Second Fallback");
    assert!(meta.needs_review);
}

#[tokio::test]
async fn upsert_fallback_title_preserves_a_verified_row() {
    let db = test_support::test_db().await;
    let (item_id, t) = seed_media_item(&db.handle).await;
    test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("Verified Title".to_owned())
            .provider(Some("tmdb".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid verified metadata"),
    )
    .await
    .expect("seed verified row");

    let wrote = upsert_fallback_title(
        &db.handle,
        item_id.clone(),
        "Filename Title".to_owned(),
        true,
    )
    .await
    .expect("guarded fallback write");
    assert!(!wrote, "a non-fallback row must not be overwritten");

    let meta = find_by_media_item_id(&db.pool, item_id)
        .await
        .expect("find verified row");
    assert_eq!(meta.title, "Verified Title");
    assert_eq!(meta.provider.as_deref(), Some("tmdb"));
    assert!(!meta.needs_review);
}

#[test]
fn new_media_metadata_builder_builds_valid_value() {
    let t = test_support::now_secs();
    let item_id = ItemId::new();
    let meta = NewMediaMetadata::builder()
        .media_item_id(item_id.clone())
        .title("Example Title")
        .year(Some(2010))
        .runtime(Some(148))
        .poster_url(Some("http://example.com/poster.jpg".to_owned()))
        .vote_average(Some(8.3))
        .created_at(t)
        .updated_at(t)
        .build()
        .expect("valid metadata");

    assert_eq!(meta.media_item_id(), item_id);
    assert_eq!(meta.title(), "Example Title");
    assert_eq!(meta.year(), Some(2010));
    assert_eq!(meta.runtime(), Some(148));
    assert_eq!(meta.poster_url(), Some("http://example.com/poster.jpg"));
    assert_eq!(meta.vote_average(), Some(8.3));
    assert_eq!(meta.overview(), None);
    assert_eq!(meta.created_at(), t);
    assert_eq!(meta.updated_at(), t);
}

#[test]
fn new_media_metadata_builder_rejects_empty_title() {
    let t = test_support::now_secs();
    let err = NewMediaMetadata::builder()
        .media_item_id(ItemId::new())
        .title("")
        .created_at(t)
        .updated_at(t)
        .build()
        .expect_err("empty title must be rejected");
    assert!(matches!(err, ModelError::InvalidModel(_)));
}

#[test]
fn media_metadata_builder_builds_valid_row() {
    let t = test_support::now_secs();
    let meta = MediaMetadata::builder()
        .id(MediaMetadataId::new())
        .media_item_id(ItemId::new())
        .title("Example Title")
        .year(Some(2010))
        .poster_url(Some("http://example.com/p.jpg".to_owned()))
        .vote_average(Some(8.3))
        .created_at(t)
        .updated_at(t)
        .build()
        .expect("valid row");

    assert_eq!(meta.title, "Example Title");
    assert_eq!(meta.year, Some(2010));
    assert_eq!(meta.poster_url.as_deref(), Some("http://example.com/p.jpg"));
    assert_eq!(meta.vote_average, Some(8.3));
}
