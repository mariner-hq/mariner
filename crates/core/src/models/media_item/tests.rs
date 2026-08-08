use crate::models::error::ModelError;
use sqlx::SqlitePool;

use super::*;
use crate::domain::{AlbumId, ItemId, LibraryId, SeasonId, ShowId};
use crate::models::{
    library, tv_season, tv_show, LibraryType, NewLibrary, NewMediaItem, NewTvSeason, NewTvShow,
};
use crate::parental::ContentRestriction;
use crate::test_support;

// ------------------------------------------------------------------
// insert
// ------------------------------------------------------------------

#[tokio::test]
async fn insert_media_item_linked_to_library() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "TV Shows".to_owned(),
            r#type: LibraryType::Tv,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/tv/s01e01.mkv".to_owned())
            .size(1_500_000_000)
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

    let joined = find_with_library_by_id(&pool, item.id)
        .await
        .expect("find media item with library");

    assert_eq!(joined.path, "/tv/s01e01.mkv");
    assert_eq!(joined.library_name, "TV Shows");
    assert_eq!(joined.library_type, "tv");
}

#[tokio::test]
async fn duplicate_library_id_path_is_rejected() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Music".to_owned(),
            r#type: LibraryType::Music,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let new_item = NewMediaItem::builder()
        .library_id(lib.id)
        .path("/music/track.flac".to_owned())
        .size(50_000_000)
        .mtime(t)
        .season_id(None)
        .episode_number(None)
        .album_id(None)
        .track_number(None)
        .created_at(t)
        .updated_at(t)
        .build()
        .expect("valid NewMediaItem");

    insert(&pool, &new_item).await.expect("first insert");

    let err = insert(&pool, &new_item)
        .await
        .expect_err("duplicate should be rejected");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("unique") || msg.contains("constraint"),
        "expected unique/constraint error, got: {err}"
    );
}

#[tokio::test]
async fn nonexistent_library_id_is_rejected() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let err = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(LibraryId::new())
            .path("/some/path.mkv".to_owned())
            .size(100_000_000)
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
    .expect_err("should fail FK constraint");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );
}

/// Two different libraries scanning the same path should each get their
/// own independent `media_items` row (the UNIQUE constraint is on
/// `(library_id, path)`, not `path` alone).
#[tokio::test]
async fn same_path_different_libraries_dont_conflict() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib_a = library::insert(
        &pool,
        &NewLibrary {
            name: "HD Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library A");

    let lib_b = library::insert(
        &pool,
        &NewLibrary {
            name: "4K Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library B");

    // Same file path in both libraries.
    let item_a = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib_a.id.clone())
            .path("/movies/the_movie.mkv".to_owned())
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
    .expect("insert in library A");

    let item_b = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib_b.id.clone())
            .path("/movies/the_movie.mkv".to_owned())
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
    .expect("insert in library B");

    // Each item has its own id.
    assert_ne!(
        item_a.id, item_b.id,
        "same path in different libraries should produce distinct rows"
    );

    // Each belongs to the correct library.
    assert_eq!(item_a.library_id, lib_a.id);
    assert_eq!(item_b.library_id, lib_b.id);

    // Each library's item list is independent.
    let items_a = find_by_library_id(&pool, lib_a.id)
        .await
        .expect("library A items");
    assert_eq!(items_a.len(), 1);
    assert_eq!(items_a[0].id, item_a.id);

    let items_b = find_by_library_id(&pool, lib_b.id)
        .await
        .expect("library B items");
    assert_eq!(items_b.len(), 1);
    assert_eq!(items_b[0].id, item_b.id);
}

// ------------------------------------------------------------------
// find_by_id
// ------------------------------------------------------------------

#[tokio::test]
async fn find_by_id_sad_not_found() {
    let pool = test_support::test_pool().await;

    let err = find_by_id(&pool, ItemId::new())
        .await
        .expect_err("should return MediaItemNotFound");

    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

// ------------------------------------------------------------------
// find_library_id (MAR-036 — single-column lookup for share scope checks)
// ------------------------------------------------------------------

#[tokio::test]
async fn find_library_id_returns_items_library() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Lib For Find".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/media/find-lib.mp4".to_owned())
            .size(1024)
            .mtime(t)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert item");

    let library_id = find_library_id(&pool, item.id)
        .await
        .expect("find_library_id should resolve");
    assert_eq!(library_id, lib.id);
}

#[tokio::test]
async fn find_library_id_missing_item_is_not_found() {
    let pool = test_support::test_pool().await;

    let err = find_library_id(&pool, ItemId::new())
        .await
        .expect_err("missing item must be MediaItemNotFound");
    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

// ------------------------------------------------------------------
// find_by_path_and_library
// ------------------------------------------------------------------

#[tokio::test]
async fn find_by_path_and_library_happy() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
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

    let found = find_by_path_and_library(&pool, "/movies/test.mkv", lib.id.clone())
        .await
        .expect("should find by path and library");

    assert_eq!(found.id, item.id);
    assert_eq!(found.path, "/movies/test.mkv");
    assert_eq!(found.library_id, lib.id);
}

#[tokio::test]
async fn find_by_path_and_library_sad_not_found() {
    let pool = test_support::test_pool().await;

    let err = find_by_path_and_library(&pool, "/nonexistent/path.mkv", LibraryId::new())
        .await
        .expect_err("should return MediaItemNotFound");

    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

// ------------------------------------------------------------------
// find_by_library_id
// ------------------------------------------------------------------

#[tokio::test]
async fn find_by_library_id_happy() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Music".to_owned(),
            r#type: LibraryType::Music,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    // Insert two items.
    insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/music/a_track.flac".to_owned())
            .size(10_000_000)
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
    .expect("insert first media item");

    insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/music/b_track.flac".to_owned())
            .size(20_000_000)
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
    .expect("insert second media item");

    let items = find_by_library_id(&pool, lib.id)
        .await
        .expect("should find items");

    assert_eq!(items.len(), 2);
    // ORDER BY path — a_track before b_track.
    assert_eq!(items[0].path, "/music/a_track.flac");
    assert_eq!(items[1].path, "/music/b_track.flac");
}

#[tokio::test]
async fn find_by_library_id_sad_empty() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Empty".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let items = find_by_library_id(&pool, lib.id)
        .await
        .expect("should return empty vec, not error");

    assert!(items.is_empty());
}

// ------------------------------------------------------------------
// update
// ------------------------------------------------------------------

#[tokio::test]
async fn update_happy() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/update_test.mkv".to_owned())
            .size(500_000_000)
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

    let new_size = 600_000_000;
    let new_mtime = t + 3600;

    let updated = update(
        &pool,
        &UpdateMediaItem {
            id: item.id.clone(),
            path: item.path.clone(),
            size: new_size,
            mtime: new_mtime,
        },
    )
    .await
    .expect("update should succeed");

    assert_eq!(updated.id, item.id);
    assert_eq!(updated.size, new_size);
    assert_eq!(updated.mtime, new_mtime);
    assert!(updated.updated_at >= t, "updated_at should be refreshed");
}

#[tokio::test]
async fn update_sad_not_found() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let err = update(
        &pool,
        &UpdateMediaItem {
            id: ItemId::new(),
            path: String::new(),
            size: 100,
            mtime: t,
        },
    )
    .await
    .expect_err("should return MediaItemNotFound");

    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

// ------------------------------------------------------------------
// delete
// ------------------------------------------------------------------

#[tokio::test]
async fn delete_happy() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/delete_me.mkv".to_owned())
            .size(300_000_000)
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

    delete(&pool, item.id.clone())
        .await
        .expect("delete should succeed");

    // Verify it's gone.
    let err = find_by_id(&pool, item.id)
        .await
        .expect_err("item should be gone");

    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

#[tokio::test]
async fn delete_sad_nonexistent() {
    let pool = test_support::test_pool().await;

    // Deleting an id that never existed should still return Ok(()).
    delete(&pool, ItemId::new())
        .await
        .expect("delete of nonexistent id should return Ok");
}

// ------------------------------------------------------------------
// search_by_title / count_search_by_title
// ------------------------------------------------------------------

#[tokio::test]
async fn search_by_title_finds_substring_match() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Search Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/found.mkv".to_owned())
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
    .expect("insert item");

    crate::models::media_metadata::insert(
        &pool,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title("Example Title".to_owned())
            .year(Some(2010))
            .runtime(Some(148))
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

    // Substring match
    let results = search_by_title(
        &pool,
        &SearchByTitle {
            query: "incept",
            media_type: None,
            offset: 0,
            limit: 20,
        },
        None,
    )
    .await
    .expect("search");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, item.id);

    // No match
    let empty = search_by_title(
        &pool,
        &SearchByTitle {
            query: "zzzznomatch",
            media_type: None,
            offset: 0,
            limit: 20,
        },
        None,
    )
    .await
    .expect("search");
    assert!(empty.is_empty());
}

#[tokio::test]
async fn search_by_title_respects_type_filter() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    // Movie library
    let movie_lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Filter Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert movie lib");

    // TV library
    let tv_lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Filter TV".to_owned(),
            r#type: LibraryType::Tv,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert tv lib");

    let movie_item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(movie_lib.id)
            .path("/movies/shared_title.mkv".to_owned())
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
    .expect("insert movie item");

    let tv_item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(tv_lib.id)
            .path("/tv/shared_title.mkv".to_owned())
            .size(500_000_000)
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
    .expect("insert tv item");

    crate::models::media_metadata::insert(
        &pool,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(movie_item.id.clone())
            .title("Shared Title".to_owned())
            .year(Some(2020))
            .runtime(Some(120))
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
    .expect("insert movie metadata");

    crate::models::media_metadata::insert(
        &pool,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(tv_item.id.clone())
            .title("Shared Title".to_owned())
            .year(Some(2021))
            .runtime(Some(45))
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
    .expect("insert tv metadata");

    // Without filter: both
    let all = search_by_title(
        &pool,
        &SearchByTitle {
            query: "Shared",
            media_type: None,
            offset: 0,
            limit: 20,
        },
        None,
    )
    .await
    .expect("search all");
    assert_eq!(all.len(), 2);

    // With movie filter
    let movies = search_by_title(
        &pool,
        &SearchByTitle {
            query: "Shared",
            media_type: Some("movie"),
            offset: 0,
            limit: 20,
        },
        None,
    )
    .await
    .expect("search movies");
    assert_eq!(movies.len(), 1);
    assert_eq!(movies[0].id, movie_item.id);

    // With tv filter
    let tv = search_by_title(
        &pool,
        &SearchByTitle {
            query: "Shared",
            media_type: Some("tv"),
            offset: 0,
            limit: 20,
        },
        None,
    )
    .await
    .expect("search tv");
    assert_eq!(tv.len(), 1);
    assert_eq!(tv[0].id, tv_item.id);
}

#[tokio::test]
async fn search_by_title_respects_pagination() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Paginate Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    // Insert 3 items all with titles containing "Page"
    for (i, title) in ["Page One", "Page Two", "Page Three"].iter().enumerate() {
        let item = insert(
            &pool,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(format!("/movies/page_{i}.mkv"))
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
        .expect("insert item");

        crate::models::media_metadata::insert(
            &pool,
            &crate::models::NewMediaMetadata::builder()
                .media_item_id(item.id)
                .title(title.to_string())
                .year(Some(2020 + i as i64))
                .runtime(Some(120))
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
    }

    // First page: limit=2
    let page1 = search_by_title(
        &pool,
        &SearchByTitle {
            query: "Page",
            media_type: None,
            offset: 0,
            limit: 2,
        },
        None,
    )
    .await
    .expect("search page1");
    assert_eq!(page1.len(), 2);

    // Second page: offset=2, limit=2
    let page2 = search_by_title(
        &pool,
        &SearchByTitle {
            query: "Page",
            media_type: None,
            offset: 2,
            limit: 2,
        },
        None,
    )
    .await
    .expect("search page2");
    assert_eq!(page2.len(), 1);
}

#[tokio::test]
async fn count_search_by_title_returns_correct_total() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Count Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    // Insert 2 items
    for (i, title) in ["Count One", "Count Two"].iter().enumerate() {
        let item = insert(
            &pool,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(format!("/movies/count_{i}.mkv"))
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
        .expect("insert item");

        crate::models::media_metadata::insert(
            &pool,
            &crate::models::NewMediaMetadata::builder()
                .media_item_id(item.id)
                .title(title.to_string())
                .year(Some(2020))
                .runtime(Some(120))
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
    }

    let count = count_search_by_title(&pool, "Count", None, None)
        .await
        .expect("count");
    assert_eq!(count, 2);

    let count_no_match = count_search_by_title(&pool, "Nonexistent", None, None)
        .await
        .expect("count no match");
    assert_eq!(count_no_match, 0);
}

// ------------------------------------------------------------------
// Parental-controls filter (MAR-034)
// ------------------------------------------------------------------

/// Seed an item with the given content rating (None = no rating data) into
/// the library, with metadata title equal to the path stem.
async fn seed_item_with_rating(
    pool: &SqlitePool,
    lib: &crate::models::Library,
    path: &str,
    rating: Option<&str>,
) -> ItemId {
    let t = test_support::now_secs();
    let item = insert(
        pool,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path(path.to_owned())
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
    .expect("insert item");

    crate::models::media_metadata::insert(
        pool,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title(path.to_owned())
            .year(None)
            .runtime(None)
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(None)
            .vote_count(None)
            .content_rating(rating.map(str::to_owned))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    item.id
}

async fn seed_parental_library(pool: &SqlitePool) -> crate::models::Library {
    let t = test_support::now_secs();
    library::insert(
        pool,
        &NewLibrary {
            name: format!("Parental {t}"),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library")
}

#[tokio::test]
async fn restriction_filter_excludes_rated_items_from_library_listing_and_count() {
    let pool = test_support::test_pool().await;
    let lib = seed_parental_library(&pool).await;

    let allowed = seed_item_with_rating(&pool, &lib, "/movies/kid.mkv", Some("G")).await;
    let restricted = seed_item_with_rating(&pool, &lib, "/movies/scary.mkv", Some("R")).await;
    let unrated = seed_item_with_rating(&pool, &lib, "/movies/unknown.mkv", None).await;

    let restriction = ContentRestriction::from_max_rating("PG-13");
    let params = FindPaginated {
        library_id: lib.id.clone(),
        offset: 0,
        limit: 20,
        sort: Default::default(),
    };
    let items = find_by_library_id_paginated(&pool, &params, Some(&restriction))
        .await
        .expect("listing");
    let ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    assert!(ids.contains(&allowed), "G <= PG-13 must be listed: {ids:?}");
    assert!(
        ids.contains(&unrated),
        "items with no rating data pass (nothing to enforce): {ids:?}"
    );
    assert!(
        !ids.contains(&restricted),
        "R > PG-13 must be excluded at the query layer: {ids:?}"
    );

    let count = count_by_library_id(&pool, lib.id, Some(&restriction))
        .await
        .expect("count");
    assert_eq!(count, 2, "count must mirror the filtered listing");

    // Without a restriction every item is listed.
    let all = find_by_library_id_paginated(&pool, &params, None)
        .await
        .expect("unrestricted listing");
    assert_eq!(all.len(), 3);
}

#[tokio::test]
async fn unknown_rating_is_treated_as_exceeding_the_max() {
    let pool = test_support::test_pool().await;
    let lib = seed_parental_library(&pool).await;

    // Regional rating outside the curated table — conservative default:
    // treated as exceeding any configured maximum.
    let regional = seed_item_with_rating(&pool, &lib, "/movies/fsk16.mkv", Some("FSK 16")).await;
    let pg = seed_item_with_rating(&pool, &lib, "/movies/pg.mkv", Some("PG")).await;

    let restriction = ContentRestriction::from_max_rating("PG-13");
    let params = FindPaginated {
        library_id: lib.id.clone(),
        offset: 0,
        limit: 20,
        sort: Default::default(),
    };
    let items = find_by_library_id_paginated(&pool, &params, Some(&restriction))
        .await
        .expect("listing");
    let ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    assert!(ids.contains(&pg));
    assert!(
        !ids.contains(&regional),
        "unknown ratings must be hidden (conservative): {ids:?}"
    );
}

#[tokio::test]
async fn restriction_filter_is_case_insensitive_on_stored_ratings() {
    let pool = test_support::test_pool().await;
    let lib = seed_parental_library(&pool).await;

    let lowercase = seed_item_with_rating(&pool, &lib, "/movies/pg13.mkv", Some("pg-13")).await;

    let restriction = ContentRestriction::from_max_rating("PG-13");
    let params = FindPaginated {
        library_id: lib.id,
        offset: 0,
        limit: 20,
        sort: Default::default(),
    };
    let items = find_by_library_id_paginated(&pool, &params, Some(&restriction))
        .await
        .expect("listing");
    assert!(
        items.iter().any(|i| i.id == lowercase),
        "stored rating case must not matter"
    );
}

#[tokio::test]
async fn restriction_filter_applies_to_search_and_count() {
    let pool = test_support::test_pool().await;
    let lib = seed_parental_library(&pool).await;

    // Same title, different ratings — search matches both, the filter hides one.
    let allowed = seed_item_with_rating(&pool, &lib, "/movies/duel_a.mkv", Some("G")).await;
    let restricted = seed_item_with_rating(&pool, &lib, "/movies/duel_b.mkv", Some("R")).await;

    let restriction = ContentRestriction::from_max_rating("PG-13");
    let params = SearchByTitle {
        query: "duel",
        media_type: None,
        offset: 0,
        limit: 20,
    };
    let items = search_by_title(&pool, &params, Some(&restriction))
        .await
        .expect("search");
    let ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    assert!(ids.contains(&allowed));
    assert!(
        !ids.contains(&restricted),
        "restricted item must be absent from search results: {ids:?}"
    );

    let count = count_search_by_title(&pool, "duel", None, Some(&restriction))
        .await
        .expect("count");
    assert_eq!(count, 1);
}

#[tokio::test]
async fn restriction_filter_applies_to_show_and_season_items() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "TV Parental".to_owned(),
            r#type: LibraryType::Tv,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let show = tv_show::insert(
        &pool,
        &NewTvShow {
            library_id: lib.id.clone(),
            title: "Parental Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let season = tv_season::insert(
        &pool,
        &NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    async fn seed_episode(
        pool: &SqlitePool,
        lib_id: LibraryId,
        season_id: crate::domain::SeasonId,
        t: i64,
        path: &str,
        number: i64,
    ) -> crate::models::MediaItem {
        insert(
            pool,
            &NewMediaItem::builder()
                .library_id(lib_id)
                .path(path.to_owned())
                .size(1024)
                .mtime(t)
                .season_id(Some(season_id))
                .episode_number(Some(number))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert episode")
    }
    let e1 = seed_episode(
        &pool,
        lib.id.clone(),
        season.id.clone(),
        t,
        "/tv/show/s01e01.mkv",
        1,
    )
    .await;
    let e2 = seed_episode(
        &pool,
        lib.id,
        season.id.clone(),
        t,
        "/tv/show/s01e02.mkv",
        2,
    )
    .await;

    crate::models::media_metadata::insert(
        &pool,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(e2.id.clone())
            .title("S01E02".to_owned())
            .content_rating(Some("TV-MA".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    let restriction = ContentRestriction::from_max_rating("PG-13");

    let show_items = find_by_show_id_paginated(
        &pool,
        &FindByShowIdPaginated {
            show_id: show.id.clone(),
            offset: 0,
            limit: 20,
        },
        Some(&restriction),
    )
    .await
    .expect("show items");
    let ids: Vec<ItemId> = show_items.iter().map(|i| i.id.clone()).collect();
    assert!(ids.contains(&e1.id));
    assert!(
        !ids.contains(&e2.id),
        "TV-MA episode must be excluded from the show listing: {ids:?}"
    );

    let count = count_by_show_id(&pool, show.id, Some(&restriction))
        .await
        .expect("show count");
    assert_eq!(count, 1);

    let season_items = find_by_season_id_paginated(
        &pool,
        &FindBySeasonIdPaginated {
            season_id: season.id.clone(),
            offset: 0,
            limit: 20,
        },
        Some(&restriction),
    )
    .await
    .expect("season items");
    assert_eq!(season_items.len(), 1);
}

// ------------------------------------------------------------------
// TV episode linking (MAR-017)
// ------------------------------------------------------------------

/// Pre-seeded TV hierarchy -- holds a library, show, and season ready for use.
struct TvTestContext {
    library_id: LibraryId,
    show_id: ShowId,
    season_id: SeasonId,
    t: i64,
}

/// Pre-seeded TV hierarchy -- holds a library, show, and season ready for use.
async fn seed_tv_hierarchy(pool: &SqlitePool) -> TvTestContext {
    let t = test_support::now_secs();
    let lib = library::insert(
        pool,
        &NewLibrary {
            name: "TV Tests".to_owned(),
            r#type: LibraryType::Tv,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed library");

    let show = tv_show::insert(
        pool,
        &NewTvShow {
            library_id: lib.id.clone(),
            title: "Test Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed show");

    let season = tv_season::insert(
        pool,
        &NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed season");

    TvTestContext {
        library_id: lib.id,
        show_id: show.id,
        season_id: season.id,
        t,
    }
}

#[tokio::test]
async fn link_to_season_sets_season_id_and_episode_number() {
    let pool = test_support::test_pool().await;
    let ctx = seed_tv_hierarchy(&pool).await;

    let item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e03.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert media item");

    // Before linking, both fields are NULL.
    assert!(item.season_id.is_none());
    assert!(item.episode_number.is_none());

    // Link to the season.
    let linked = link_to_season_via_pool(
        &pool,
        &LinkToSeasonParams {
            id: item.id.clone(),
            season_id: ctx.season_id.clone(),
            episode_number: 3,
        },
    )
    .await
    .expect("link_to_season");

    assert_eq!(linked.id, item.id);
    assert_eq!(linked.season_id, Some(ctx.season_id));
    assert_eq!(linked.episode_number, Some(3));
    // Other fields are unchanged.
    assert_eq!(linked.path, "/tv/test_show/s01e03.mkv");
    assert_eq!(linked.size, 500_000_000);
}

#[tokio::test]
async fn link_to_season_nonexistent_item_returns_not_found() {
    let pool = test_support::test_pool().await;
    let ctx = seed_tv_hierarchy(&pool).await;
    let missing = ItemId::new();

    let err = link_to_season_via_pool(
        &pool,
        &LinkToSeasonParams {
            id: missing.clone(),
            season_id: ctx.season_id,
            episode_number: 1,
        },
    )
    .await
    .expect_err("should fail");
    assert!(
        matches!(&err, ModelError::MediaItemNotFound(id) if id == missing.as_str()),
        "expected MediaItemNotFound, got: {err}"
    );
}

#[tokio::test]
async fn duplicate_season_episode_is_rejected() {
    let pool = test_support::test_pool().await;
    let ctx = seed_tv_hierarchy(&pool).await;

    // Insert two episode files.
    let episode_a = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e05.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(ctx.season_id.clone()))
            .episode_number(Some(5))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode A");

    // Attempt to link episode B to the same (season_id, episode_number).
    // Should fail with a UNIQUE constraint violation on the partial index.
    let episode_b = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e05_alt.mkv".to_owned())
            .size(600_000_000)
            .mtime(ctx.t)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode B");

    // Use link_to_season (same as what the enrichment pipeline will use).
    let err = link_to_season_via_pool(
        &pool,
        &LinkToSeasonParams {
            id: episode_b.id,
            season_id: ctx.season_id.clone(),
            episode_number: 5,
        },
    )
    .await
    .expect_err("duplicate season+episode should be rejected");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("unique") || msg.contains("constraint"),
        "expected UNIQUE constraint violation, got: {err}"
    );

    // Episode A is still intact.
    let found = find_by_id(&pool, episode_a.id).await.expect("episode A");
    assert_eq!(found.season_id, Some(ctx.season_id));
    assert_eq!(found.episode_number, Some(5));
}

#[tokio::test]
async fn movie_round_trips_with_null_season_id() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert movie library");

    let item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/example_title.mkv".to_owned())
            .size(2_000_000_000)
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
    .expect("insert movie");

    // After insert, season fields are NULL.
    assert!(item.season_id.is_none(), "movie should have no season_id");
    assert!(
        item.episode_number.is_none(),
        "movie should have no episode_number"
    );

    // Round-trip through find_by_id.
    let found = find_by_id(&pool, item.id.clone())
        .await
        .expect("find_by_id");
    assert!(found.season_id.is_none());
    assert!(found.episode_number.is_none());

    // Round-trip through find_with_library_by_id.
    let joined = find_with_library_by_id(&pool, item.id)
        .await
        .expect("find_with_library_by_id");
    assert!(joined.season_id.is_none());
    assert!(joined.episode_number.is_none());
    assert_eq!(joined.library_name, "Movies");
    assert_eq!(joined.library_type, "movie");
}

#[tokio::test]
async fn find_by_season_id_returns_episodes_ordered() {
    let pool = test_support::test_pool().await;
    let ctx = seed_tv_hierarchy(&pool).await;

    // Insert episode 2 first, then episode 1.
    let _e2 = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e02.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(ctx.season_id.clone()))
            .episode_number(Some(2))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode 2");

    let _e1 = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e01.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(ctx.season_id.clone()))
            .episode_number(Some(1))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode 1");

    let episodes = find_by_season_id(&pool, ctx.season_id)
        .await
        .expect("find_by_season_id");
    assert_eq!(episodes.len(), 2);
    assert_eq!(episodes[0].episode_number, Some(1));
    assert_eq!(episodes[1].episode_number, Some(2));
}

#[tokio::test]
async fn find_by_show_id_returns_episodes_across_seasons() {
    let pool = test_support::test_pool().await;
    let ctx = seed_tv_hierarchy(&pool).await;

    // Create a second season under the same show.
    let season2 = tv_season::insert(
        &pool,
        &NewTvSeason {
            show_id: ctx.show_id.clone(),
            season_number: 2,
            provider_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert season 2");

    // Link episode 5 to season 1.
    let _e_s1e5 = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e05.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(ctx.season_id.clone()))
            .episode_number(Some(5))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert s01e05");

    // Link episode 1 to season 2.
    let _e_s2e1 = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s02e01.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(season2.id.clone()))
            .episode_number(Some(1))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert s02e01");

    let episodes = find_by_show_id(&pool, ctx.show_id.clone())
        .await
        .expect("find_by_show_id");

    // Ordered by season_number, then episode_number: s01e05, then s02e01.
    assert_eq!(episodes.len(), 2);
    assert_eq!(episodes[0].season_id, Some(ctx.season_id));
    assert_eq!(episodes[0].episode_number, Some(5));
    assert_eq!(episodes[1].season_id, Some(season2.id));
    assert_eq!(episodes[1].episode_number, Some(1));
}

// ------------------------------------------------------------------
// find_next_after_episode — MAR-025 "next up"
// ------------------------------------------------------------------

/// Helper: insert an episode linked directly to a season (episode_number
/// set at insert time, like the enrichment pipeline leaves them).
async fn insert_episode(
    pool: &SqlitePool,
    library_id: LibraryId,
    season_id: SeasonId,
    episode_number: i64,
    t: i64,
) -> crate::domain::ItemId {
    insert(
        pool,
        &NewMediaItem::builder()
            .library_id(library_id)
            // season id in the path keeps rows unique across seasons
            // (UNIQUE(library_id, path)).
            .path(format!(
                "/tv/test_show/s{}e{episode_number:02}.mkv",
                season_id
            ))
            .size(500_000_000)
            .mtime(t)
            .season_id(Some(season_id))
            .episode_number(Some(episode_number))
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode")
    .id
}

#[tokio::test]
async fn find_next_after_episode_returns_next_episode_in_same_season() {
    let pool = test_support::test_pool().await;
    let ctx = seed_tv_hierarchy(&pool).await;

    // s01e01 and s01e02 in season 1.
    insert_episode(
        &pool,
        ctx.library_id.clone(),
        ctx.season_id.clone(),
        1,
        ctx.t,
    )
    .await;
    let _e2 = insert_episode(
        &pool,
        ctx.library_id.clone(),
        ctx.season_id.clone(),
        2,
        ctx.t,
    )
    .await;
    insert_episode(&pool, ctx.library_id, ctx.season_id.clone(), 3, ctx.t).await;

    // After s01e02: the next episode in the same season is s01e03.
    let next = find_next_after_episode(
        &pool,
        &NextEpisodeParams {
            show_id: ctx.show_id,
            season_number: 1,
            episode_number: 2,
        },
    )
    .await
    .expect("find_next_after_episode")
    .expect("a next episode exists");

    assert_eq!(next.season_id, Some(ctx.season_id));
    assert_eq!(next.episode_number, Some(3));
}

#[tokio::test]
async fn find_next_after_episode_falls_back_to_next_season() {
    let pool = test_support::test_pool().await;
    let ctx = seed_tv_hierarchy(&pool).await;

    // Season 2 under the same show.
    let season2 = tv_season::insert(
        &pool,
        &NewTvSeason {
            show_id: ctx.show_id.clone(),
            season_number: 2,
            provider_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert season 2");

    // s01e01 is the only episode of season 1; season 2 has s02e01 and s02e02.
    insert_episode(
        &pool,
        ctx.library_id.clone(),
        ctx.season_id.clone(),
        1,
        ctx.t,
    )
    .await;
    let _s2e1 = insert_episode(&pool, ctx.library_id.clone(), season2.id.clone(), 1, ctx.t).await;
    insert_episode(&pool, ctx.library_id, season2.id.clone(), 2, ctx.t).await;

    // After s01e01: season 1 has nothing left, so next is s02e01.
    let next = find_next_after_episode(
        &pool,
        &NextEpisodeParams {
            show_id: ctx.show_id,
            season_number: 1,
            episode_number: 1,
        },
    )
    .await
    .expect("find_next_after_episode")
    .expect("a next episode exists");

    assert_eq!(next.season_id, Some(season2.id));
    assert_eq!(next.episode_number, Some(1));
}

#[tokio::test]
async fn find_next_after_episode_returns_none_after_last_episode() {
    let pool = test_support::test_pool().await;
    let ctx = seed_tv_hierarchy(&pool).await;

    insert_episode(
        &pool,
        ctx.library_id.clone(),
        ctx.season_id.clone(),
        1,
        ctx.t,
    )
    .await;
    insert_episode(&pool, ctx.library_id, ctx.season_id, 2, ctx.t).await;

    // s01e02 is the last episode of the show — nothing follows.
    let next = find_next_after_episode(
        &pool,
        &NextEpisodeParams {
            show_id: ctx.show_id,
            season_number: 1,
            episode_number: 2,
        },
    )
    .await
    .expect("find_next_after_episode");
    assert!(next.is_none(), "last episode has no next up");
}

#[tokio::test]
async fn find_next_after_episode_ignores_other_shows() {
    let pool = test_support::test_pool().await;
    let ctx = seed_tv_hierarchy(&pool).await;

    // A second, unrelated show with its own season 1 episode 1.
    let other_show = tv_show::insert(
        &pool,
        &NewTvShow {
            library_id: ctx.library_id.clone(),
            title: "Other Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert other show");
    let other_season = tv_season::insert(
        &pool,
        &NewTvSeason {
            show_id: other_show.id,
            season_number: 1,
            provider_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert other season");
    insert_episode(&pool, ctx.library_id, other_season.id, 1, ctx.t).await;

    // The original show has no episodes — next-up must not leak across shows.
    let next = find_next_after_episode(
        &pool,
        &NextEpisodeParams {
            show_id: ctx.show_id,
            season_number: 1,
            episode_number: 1,
        },
    )
    .await
    .expect("find_next_after_episode");
    assert!(next.is_none(), "other shows' episodes must not be returned");
}

// ── MAR-018: album / track_number ──────────────────────────────────

#[tokio::test]
async fn link_to_album_nonexistent_album_returns_album_not_found() {
    let pool = test_support::test_pool().await;
    let missing_album = AlbumId::new();

    let err = link_to_album_via_pool(
        &pool,
        &LinkToAlbumParams {
            id: ItemId::new(),
            album_id: missing_album.clone(),
            track_number: 1,
        },
    )
    .await
    .expect_err("should fail");

    assert!(
        matches!(&err, ModelError::AlbumNotFound(id) if id == missing_album.as_str()),
        "expected AlbumNotFound, got: {err}"
    );
}

#[tokio::test]
async fn insert_media_item_with_album_id_and_track_number_round_trips() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    // Seed an artist and album.
    let artist = crate::models::artist::insert(
        &pool,
        &crate::models::NewArtist::builder()
            .name("Daft Punk")
            .provider_id(None)
            .provider(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewArtist"),
    )
    .await
    .expect("insert artist");

    let album = crate::models::album::insert_via_pool(
        &pool,
        &crate::models::NewAlbum::builder()
            .artist_id(artist.id)
            .title("Discovery")
            .year(Some(2001))
            .provider_id(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewAlbum"),
    )
    .await
    .expect("insert album");

    // Seed a music library.
    let lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Music".to_owned(),
            r#type: LibraryType::Music,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    // Insert an item linked to the album.
    let item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/music/daft_punk/discovery/01_one_more_time.flac".to_owned())
            .size(50_000_000)
            .mtime(t)
            .season_id(None)
            .episode_number(None)
            .album_id(Some(album.id.clone()))
            .track_number(Some(1))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert media item");

    assert_eq!(item.album_id, Some(album.id.clone()));
    assert_eq!(item.track_number, Some(1));

    // Round-trip through find_by_id.
    let found = find_by_id(&pool, item.id).await.expect("find_by_id");
    assert_eq!(found.album_id, Some(album.id));
    assert_eq!(found.track_number, Some(1));

    // A movie item in a different library should still have NULL album fields.
    let movie_lib = library::insert(
        &pool,
        &NewLibrary {
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert movie library");

    let movie_item = insert(
        &pool,
        &NewMediaItem::builder()
            .library_id(movie_lib.id)
            .path("/movies/example_title.mkv".to_owned())
            .size(2_000_000_000)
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
    .expect("insert movie item");

    assert_eq!(movie_item.album_id, None);
    assert_eq!(movie_item.track_number, None);
}

// ------------------------------------------------------------------
// NewMediaItem::builder (ADR-026)
// ------------------------------------------------------------------

#[test]
fn new_media_item_builder_builds_valid_item() {
    let t = test_support::now_secs();
    let library_id = LibraryId::new();
    let season_id = SeasonId::new();
    let album_id = AlbumId::new();
    let item = NewMediaItem::builder()
        .library_id(library_id.clone())
        .path("/movies/example_title.mkv")
        .size(1_000_000_000)
        .mtime(t)
        .season_id(Some(season_id.clone()))
        .episode_number(Some(3))
        .album_id(Some(album_id.clone()))
        .track_number(Some(2))
        .created_at(t)
        .updated_at(t)
        .build()
        .expect("valid item");

    assert_eq!(item.library_id(), library_id);
    assert_eq!(item.path(), "/movies/example_title.mkv");
    assert_eq!(item.size(), 1_000_000_000);
    assert_eq!(item.mtime(), t);
    assert_eq!(item.season_id(), Some(season_id));
    assert_eq!(item.episode_number(), Some(3));
    assert_eq!(item.album_id(), Some(album_id));
    assert_eq!(item.track_number(), Some(2));
    assert_eq!(item.created_at(), t);
    assert_eq!(item.updated_at(), t);
}

#[test]
fn new_media_item_builder_rejects_empty_path() {
    let t = test_support::now_secs();
    let err = NewMediaItem::builder()
        .library_id(LibraryId::new())
        .path("")
        .size(1)
        .mtime(t)
        .created_at(t)
        .updated_at(t)
        .build()
        .expect_err("empty path must be rejected");
    assert!(matches!(err, ModelError::InvalidModel(_)));
}

#[test]
fn new_media_item_builder_requires_non_optional_fields() {
    let t = test_support::now_secs();
    let err = NewMediaItem::builder()
        .path("/movies/x.mkv")
        .size(1)
        .mtime(t)
        .created_at(t)
        .updated_at(t)
        .build()
        .expect_err("missing library_id must be rejected");
    assert!(matches!(err, ModelError::InvalidModel(_)));
}
