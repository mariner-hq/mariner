use crate::models::error::ModelError;
use crate::models::LibraryType;
use crate::test_support;
use crate::{DownloadId, ItemId, UserId};

async fn setup(db: &test_support::TestDb) -> (UserId, ItemId) {
    let user = test_support::seed_user(&db.handle, "testuser", false).await;
    let lib =
        test_support::seed_library(&db.handle, "testlib", LibraryType::Movie, "/testlib").await;
    let item = test_support::seed_media_item(&db.handle, &lib.id, "/test/movie.mkv").await;
    (user.id, item.id)
}

#[tokio::test]
async fn insert_and_find_download() {
    let db = test_support::test_db().await;
    let (user_id, item_id) = setup(&db).await;

    let inserted = test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "device-abc",
        "/tmp/test.mp4",
        123456,
        2000 + 86400,
    )
    .await;
    assert_eq!(inserted.user_id, user_id);
    assert_eq!(inserted.media_item_id, item_id);
    assert_eq!(inserted.device_id, "device-abc");
    assert_eq!(inserted.file_size, 123456);

    let found = super::repo::find_by_id(&db.pool, inserted.id.clone())
        .await
        .unwrap();
    assert_eq!(found.id, inserted.id);
    assert_eq!(found.device_id, "device-abc");
}

#[tokio::test]
async fn find_by_id_not_found() {
    let pool = test_support::test_pool().await;
    let err = super::repo::find_by_id(&pool, DownloadId::new())
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::DownloadNotFound(_)));
}

#[tokio::test]
async fn find_active_by_user_and_device_filters_expired() {
    let db = test_support::test_db().await;
    let (user_id, item_id) = setup(&db).await;

    // Active download.
    test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "device-1",
        "/tmp/active.mp4",
        100,
        5000,
    )
    .await;

    // Expired download.
    test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "device-1",
        "/tmp/expired.mp4",
        200,
        1500,
    )
    .await;

    // Different device — same user, should not appear.
    test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "device-2",
        "/tmp/other.mp4",
        300,
        5000,
    )
    .await;

    let active = super::repo::find_active_by_user_and_device(&db.pool, user_id, "device-1", 2000)
        .await
        .unwrap();
    assert_eq!(
        active.len(),
        1,
        "only the non-expired download should be returned"
    );
    assert_eq!(active[0].file_size, 100);
}

#[tokio::test]
async fn find_active_by_user_returns_across_all_devices() {
    let db = test_support::test_db().await;
    let (user_id, item_id) = setup(&db).await;

    // Two downloads on different devices.
    test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "device-a",
        "/tmp/a.mp4",
        100,
        5000,
    )
    .await;
    test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "device-b",
        "/tmp/b.mp4",
        200,
        5000,
    )
    .await;

    // Expired — should not appear.
    test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "device-c",
        "/tmp/c.mp4",
        300,
        1500,
    )
    .await;

    let all = super::repo::find_active_by_user(&db.pool, user_id, 2000)
        .await
        .unwrap();
    assert_eq!(
        all.len(),
        2,
        "should return active downloads across all devices"
    );
}

#[tokio::test]
async fn count_active_by_user_and_device() {
    let db = test_support::test_db().await;
    let (user_id, item_id) = setup(&db).await;

    for i in 0..3 {
        test_support::seed_download(
            &db.handle,
            &user_id,
            &item_id,
            "phone-1",
            &format!("/tmp/dl{}.mp4", i),
            100 * (i + 1),
            5000,
        )
        .await;
    }

    let count =
        super::repo::count_active_by_user_and_device(&db.pool, user_id.clone(), "phone-1", 2000)
            .await
            .unwrap();
    assert_eq!(count, 3);

    let count = super::repo::count_active_by_user_and_device(&db.pool, user_id, "phone-1", 6000)
        .await
        .unwrap();
    assert_eq!(count, 0, "all expired at time 6000");
}

#[tokio::test]
async fn delete_by_id_removes_row() {
    let db = test_support::test_db().await;
    let (user_id, item_id) = setup(&db).await;

    let inserted = test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "dev",
        "/tmp/dl.mp4",
        100,
        5000,
    )
    .await;

    let deleted = super::repo::delete_by_id(&db.handle, inserted.id.clone())
        .await
        .unwrap();
    assert!(deleted);

    // Second delete should return false.
    let deleted_again = super::repo::delete_by_id(&db.handle, inserted.id.clone())
        .await
        .unwrap();
    assert!(!deleted_again);

    // Should not be found.
    let err = super::repo::find_by_id(&db.pool, inserted.id)
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::DownloadNotFound(_)));
}

#[tokio::test]
async fn find_expired_returns_only_expired() {
    let db = test_support::test_db().await;
    let (user_id, item_id) = setup(&db).await;

    test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "dev",
        "/tmp/active.mp4",
        100,
        5000,
    )
    .await;

    test_support::seed_download(
        &db.handle,
        &user_id,
        &item_id,
        "dev",
        "/tmp/expired.mp4",
        200,
        1500,
    )
    .await;

    let expired_rows = super::repo::find_expired(&db.pool, 2000).await.unwrap();
    assert_eq!(expired_rows.len(), 1);
    assert_eq!(expired_rows[0].file_size, 200);
}
