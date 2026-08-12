use crate::domain::{ItemId, LibraryId};
use crate::models::library::{Library, LibraryType};
use crate::models::media_item::{self, NewMediaItem};
use crate::test_support;
use crate::test_support::{now_secs, test_pool};
use crate::write_actor::WriteActorHandle;

use super::*;
use crate::models::ModelError;

fn now() -> i64 {
    now_secs()
}

async fn insert_test_library(handle: &WriteActorHandle) -> Library {
    let t = now();
    test_support::seed_library(
        handle,
        &format!("test_lib_trickplay_{}", t),
        LibraryType::Movie,
        "",
    )
    .await
}

async fn insert_test_item(handle: &WriteActorHandle, library_id: LibraryId, path: &str) -> ItemId {
    let t = now();
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id)
            .path(path.to_owned())
            .size(1024)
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
    .expect("insert item")
    .id
}

fn sample_result() -> TrickplaySpriteResult {
    TrickplaySpriteResult {
        frame_count: 72,
        interval_seconds: 10,
        thumb_width: 320,
        thumb_height: 180,
        tile_columns: 10,
        tile_rows: 8,
        sprite_path: "item/sprite.jpg".into(),
        manifest_json: r#"[{"t":0,"x":0,"y":0},{"t":10,"x":320,"y":0}]"#.into(),
    }
}

// -------------------------------------------------------------------
// Store / read
// -------------------------------------------------------------------

#[tokio::test]
async fn store_and_find_trickplay_data() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/v/test.mkv").await;

    let result = sample_result();
    let mtime = 1234567890;

    let stored = repo::store_trickplay_data(&pool, &db.handle, item.clone(), &result, mtime)
        .await
        .expect("store");
    assert_eq!(stored.media_item_id, item);
    assert_eq!(stored.frame_count, 72);
    assert_eq!(stored.sprite_path, "item/sprite.jpg");

    let found = repo::find_optional_by_media_item_id(&pool, item)
        .await
        .expect("find")
        .expect("present");
    assert_eq!(found, stored);
}

#[tokio::test]
async fn find_missing_returns_none() {
    let pool = test_pool().await;
    let missing = ItemId::new();
    let found = repo::find_optional_by_media_item_id(&pool, missing)
        .await
        .expect("find");
    assert!(found.is_none());
}

#[tokio::test]
async fn find_by_id_returns_not_found_error() {
    let pool = test_pool().await;
    let missing = ItemId::new();
    let err = repo::find_by_media_item_id(&pool, missing)
        .await
        .expect_err("should be not found");
    assert!(matches!(err, ModelError::TrickplayNotFound(_)));
}

#[tokio::test]
async fn re_generation_upserts() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/v/test.mkv").await;

    let first = TrickplaySpriteResult {
        frame_count: 50,
        interval_seconds: 10,
        thumb_width: 160,
        thumb_height: 90,
        tile_columns: 5,
        tile_rows: 10,
        sprite_path: "v1.jpg".into(),
        manifest_json: r#"[]"#.into(),
    };
    let stored1 = repo::store_trickplay_data(&pool, &db.handle, item.clone(), &first, 100)
        .await
        .expect("first store");
    assert_eq!(stored1.frame_count, 50);

    let second = TrickplaySpriteResult {
        frame_count: 100,
        interval_seconds: 5,
        thumb_width: 320,
        thumb_height: 180,
        tile_columns: 10,
        tile_rows: 10,
        sprite_path: "v2.jpg".into(),
        manifest_json: r#"[{"t":0,"x":0,"y":0}]"#.into(),
    };
    let stored2 = repo::store_trickplay_data(&pool, &db.handle, item.clone(), &second, 200)
        .await
        .expect("second store");

    assert_eq!(stored2.frame_count, 100);
    assert_eq!(stored2.interval_seconds, 5);
    assert_eq!(stored2.sprite_path, "v2.jpg");
    assert_eq!(stored2.id, stored1.id);
    assert_eq!(stored2.created_at, stored1.created_at);
    assert!(stored2.updated_at >= stored1.updated_at);

    let found = repo::find_by_media_item_id(&pool, item)
        .await
        .expect("find");
    assert_eq!(found, stored2);
}

#[tokio::test]
async fn store_preserves_source_mtime() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/v/test.mkv").await;

    let mtime = 9876543210i64;
    let stored =
        repo::store_trickplay_data(&pool, &db.handle, item.clone(), &sample_result(), mtime)
            .await
            .expect("store");
    assert_eq!(stored.source_mtime, mtime);
}

// -------------------------------------------------------------------
// CASCADE (deliberate exception to ADR-011's RESTRICT-everywhere default)
// -------------------------------------------------------------------

#[tokio::test]
async fn deleting_media_item_cascades_trickplay_data() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let lib = insert_test_library(&db.handle).await;
    let item = insert_test_item(&db.handle, lib.id, "/v/test.mkv").await;

    repo::store_trickplay_data(&pool, &db.handle, item.clone(), &sample_result(), 100)
        .await
        .expect("store");

    media_item::delete(&db.handle, item.clone())
        .await
        .expect("delete media item");

    assert!(
        repo::find_optional_by_media_item_id(&pool, item.clone())
            .await
            .expect("find")
            .is_none(),
        "trickplay row must be cascade-deleted"
    );
}
