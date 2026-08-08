use crate::domain::LibraryId;
use crate::models::error::ModelError;
use crate::models::user::{self, NewUser};
use crate::models::{NewMediaItem, ScanStatus};

use super::*;
use crate::test_support;

fn new_lib(name: &str, r#type: LibraryType, path: &str) -> NewLibrary {
    let t = test_support::now_secs();
    NewLibrary {
        name: name.to_owned(),
        r#type,
        path: path.to_owned(),
        created_at: t,
        updated_at: t,
    }
}

#[tokio::test]
async fn insert_and_query_library() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let new_lib = NewLibrary {
        name: "Movies".to_owned(),
        r#type: LibraryType::Movie,
        path: "/media/movies".to_owned(),
        created_at: t,
        updated_at: t,
    };
    let lib = insert(&pool, &new_lib).await.expect("insert library");

    assert_eq!(lib.name, "Movies");
    assert_eq!(lib.r#type, LibraryType::Movie);
    assert_eq!(lib.path, "/media/movies");
    assert_eq!(lib.last_scan_at, None);
    assert_eq!(lib.scan_status, ScanStatus::Idle);
    assert_eq!(lib.created_at, t);
    assert_eq!(lib.updated_at, t);
    assert!(!lib.id.as_str().is_empty(), "should have a generated id");

    // Verify find_by_id round-trips.
    let found = find_by_id(&pool, lib.id.clone()).await.expect("find_by_id");
    assert_eq!(found.id, lib.id);
}

#[tokio::test]
async fn insert_duplicate_name_is_rejected() {
    let pool = test_support::test_pool().await;

    insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/movies"),
    )
    .await
    .expect("first insert");

    let err = insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/other"),
    )
    .await
    .expect_err("duplicate name should be rejected");

    assert!(
        matches!(&err, ModelError::DuplicateLibrary(name) if name == "Movies"),
        "expected DuplicateLibrary, got {err:?}"
    );
}

#[tokio::test]
async fn insert_allows_same_path_under_different_names() {
    let pool = test_support::test_pool().await;

    // The UNIQUE constraint is on name, not path — two libraries may point at
    // the same folder (unusual, but the schema allows it and it must not
    // break inserts).
    insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/media"),
    )
    .await
    .expect("first insert");
    insert(
        &pool,
        &new_lib("Home Videos", LibraryType::Other, "/media/media"),
    )
    .await
    .expect("same path under a different name is allowed");
}

#[tokio::test]
async fn find_by_path_returns_row_when_present() {
    let pool = test_support::test_pool().await;

    insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/movies"),
    )
    .await
    .expect("insert");

    let found = find_by_path(&pool, "/media/movies")
        .await
        .expect("find_by_path");
    assert_eq!(found.map(|l| l.name).as_deref(), Some("Movies"));
}

#[tokio::test]
async fn find_by_path_returns_none_when_absent() {
    let pool = test_support::test_pool().await;

    let found = find_by_path(&pool, "/media/does-not-exist")
        .await
        .expect("find_by_path");
    assert!(found.is_none(), "no row should match an unknown path");
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let pool = test_support::test_pool().await;
    let missing = LibraryId::new();

    let err = find_by_id(&pool, missing.clone())
        .await
        .expect_err("should fail");

    assert!(
        matches!(&err, ModelError::LibraryNotFound(id) if id == missing.as_str()),
        "expected LibraryNotFound, got: {err}"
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

    let _a = insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/movies"),
    )
    .await
    .expect("insert Movies");
    let _b = insert(&pool, &new_lib("TV Shows", LibraryType::Tv, "/media/tv"))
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

    let lib = insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/movies"),
    )
    .await
    .expect("insert library");

    let updated = update(
        &pool,
        &UpdateLibrary {
            id: lib.id.clone(),
            name: "Films".to_owned(),
            r#type: LibraryType::Other,
            path: None,
        },
    )
    .await
    .expect("update library");

    assert_eq!(updated.id, lib.id);
    assert_eq!(updated.name, "Films");
    assert_eq!(updated.r#type, LibraryType::Other);
    // Path untouched when `path` is None.
    assert_eq!(updated.path, "/media/movies");
    // created_at is preserved.
    assert_eq!(updated.created_at, lib.created_at);
    // updated_at moved forward.
    assert!(
        updated.updated_at >= lib.updated_at,
        "updated_at should not have regressed"
    );
}

#[tokio::test]
async fn update_library_path() {
    let pool = test_support::test_pool().await;

    let lib = insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/movies"),
    )
    .await
    .expect("insert library");

    let updated = update(
        &pool,
        &UpdateLibrary {
            id: lib.id.clone(),
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: Some("/media/films".to_owned()),
        },
    )
    .await
    .expect("update library");

    assert_eq!(updated.path, "/media/films");
}

#[tokio::test]
async fn update_nonexistent_library_returns_not_found() {
    let pool = test_support::test_pool().await;
    let missing = LibraryId::new();

    let err = update(
        &pool,
        &UpdateLibrary {
            id: missing.clone(),
            name: "Ghost".to_owned(),
            r#type: LibraryType::Music,
            path: None,
        },
    )
    .await
    .expect_err("should fail");

    assert!(
        matches!(&err, ModelError::LibraryNotFound(id) if id == missing.as_str()),
        "expected LibraryNotFound, got: {err}"
    );
}

#[tokio::test]
async fn scan_status_functions_round_trip() {
    let pool = test_support::test_pool().await;

    let lib = insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/movies"),
    )
    .await
    .expect("insert library");

    set_scan_status(&pool, lib.id.clone(), ScanStatus::Scanning)
        .await
        .expect("set scanning");
    let scanning = find_by_id(&pool, lib.id.clone()).await.expect("find");
    assert_eq!(scanning.scan_status, ScanStatus::Scanning);

    let completed_at = test_support::now_secs();
    record_scan_completed(&pool, lib.id.clone(), completed_at)
        .await
        .expect("record completed");
    let done = find_by_id(&pool, lib.id).await.expect("find");
    assert_eq!(done.scan_status, ScanStatus::Idle);
    assert_eq!(done.last_scan_at, Some(completed_at));
}

#[tokio::test]
async fn delete_library_without_media_succeeds() {
    let pool = test_support::test_pool().await;

    let lib = insert(&pool, &new_lib("Music", LibraryType::Music, "/media/music"))
        .await
        .expect("insert library");

    delete_cascade(&pool, lib.id.clone())
        .await
        .expect("delete should succeed");

    // Verify it's actually gone.
    let err = find_by_id(&pool, lib.id).await.expect_err("should be gone");
    assert!(matches!(&err, ModelError::LibraryNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_library_is_noop() {
    let pool = test_support::test_pool().await;

    // Deleting a non-existent id is not an error — DELETE matches zero rows.
    delete_cascade(&pool, LibraryId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_library_removes_items_and_dependents() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let lib = insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/movies"),
    )
    .await
    .expect("insert library");

    // A media item with metadata + override + favorite + playback state, so
    // every RESTRICT chain that would block a plain DELETE is exercised.
    let item = crate::models::media_item::insert(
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

    let item_id = item.id.clone();

    // A real user — favorites and share tokens FK to users.
    let user = user::insert(
        &pool,
        &NewUser {
            username: "owner".to_owned(),
            password_hash: "x".to_owned(),
            display_name: None,
            is_admin: true,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    crate::models::media_metadata::insert(
        &pool,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title("Test".to_owned())
            .year(None)
            .runtime(None)
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(None)
            .vote_count(None)
            .content_rating(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid metadata"),
    )
    .await
    .expect("insert metadata");

    crate::models::metadata_override::insert(
        &pool,
        &crate::models::NewMetadataOverride {
            media_item_id: item_id.clone(),
            field_name: "title".to_owned(),
            override_value: "Override".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert override");

    crate::models::favorite::add(&pool, user.id.clone(), item_id.clone())
        .await
        .expect("insert favorite");

    // A library-scoped share token that must be removed before the library.
    crate::models::share_token::insert(
        &pool,
        &crate::models::NewShareToken {
            token: "tok-1".to_owned(),
            scope: crate::models::ShareScope::Library,
            library_id: Some(lib.id.clone()),
            item_id: None,
            created_by: user.id.clone(),
            created_at: t,
            expires_at: None,
        },
    )
    .await
    .expect("insert share token");

    delete_cascade(&pool, lib.id.clone())
        .await
        .expect("cascade delete should succeed");

    // Library is gone.
    let err = find_by_id(&pool, lib.id.clone())
        .await
        .expect_err("library gone");
    assert!(matches!(&err, ModelError::LibraryNotFound(_)));

    // The item and its dependents are gone (no orphaned rows).
    let item_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_items")
        .fetch_one(&pool)
        .await
        .expect("count items");
    assert_eq!(item_rows.0, 0, "media_items should be empty");

    let meta_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_metadata")
        .fetch_one(&pool)
        .await
        .expect("count metadata");
    assert_eq!(meta_rows.0, 0, "media_metadata should be empty");

    let override_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM metadata_overrides")
        .fetch_one(&pool)
        .await
        .expect("count overrides");
    assert_eq!(override_rows.0, 0, "metadata_overrides should be empty");

    let favorite_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM user_favorites")
        .fetch_one(&pool)
        .await
        .expect("count favorites");
    assert_eq!(favorite_rows.0, 0, "user_favorites should be empty");

    let token_rows: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM share_tokens")
        .fetch_one(&pool)
        .await
        .expect("count tokens");
    assert_eq!(token_rows.0, 0, "share_tokens should be empty");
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

    insert(
        &pool,
        &new_lib("Movies", LibraryType::Movie, "/media/movies"),
    )
    .await
    .expect("insert Movies");
    insert(&pool, &new_lib("Books", LibraryType::Other, "/media/books"))
        .await
        .expect("insert Books");

    let cnt = count(&pool).await.expect("count");
    assert_eq!(cnt, 2);
}
