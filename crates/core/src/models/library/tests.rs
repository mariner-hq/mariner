use crate::domain::LibraryId;
use crate::models::error::ModelError;
use crate::models::NewMediaItem;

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
    assert!(!lib.id.as_str().is_empty(), "should have a generated id");

    // Verify find_by_id round-trips.
    let found = find_by_id(&pool, lib.id.clone()).await.expect("find_by_id");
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
            id: lib.id.clone(),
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
    let missing = LibraryId::new();

    let err = update(
        &pool,
        &UpdateLibrary {
            id: missing.clone(),
            name: "Ghost".to_owned(),
            r#type: LibraryType::Music,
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

    delete(&pool, lib.id.clone())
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
    delete(&pool, LibraryId::new())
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

    // Attempt to delete the library — should fail with FK constraint.
    let err = delete(&pool, lib.id.clone())
        .await
        .expect_err("delete should fail");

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
