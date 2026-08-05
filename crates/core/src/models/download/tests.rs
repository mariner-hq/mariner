use super::model::NewDownload;
use super::repo;
use crate::models::error::ModelError;
use crate::test_support;
use crate::{DownloadId, ItemId, LibraryId, UserId};

async fn setup(pool: &sqlx::SqlitePool) -> (UserId, ItemId) {
    // Seed a user and a media item so FK constraints are satisfied.
    let user_id = UserId::new();
    sqlx::query(
        "INSERT INTO users (id, username, password_hash, is_admin, created_at, updated_at)
         VALUES (?1, 'testuser', 'hash', 0, 1000, 1000)",
    )
    .bind(&user_id)
    .execute(pool)
    .await
    .unwrap();

    let lib_id = LibraryId::new();
    sqlx::query(
        "INSERT INTO libraries (id, name, type, created_at, updated_at)
         VALUES (?1, 'testlib', 'movie', 1000, 1000)",
    )
    .bind(&lib_id)
    .execute(pool)
    .await
    .unwrap();

    let item_id = ItemId::new();
    sqlx::query(
        "INSERT INTO media_items (id, library_id, path, size, mtime, created_at, updated_at)
         VALUES (?1, ?2, '/test/movie.mkv', 1000, 1000, 1000, 1000)",
    )
    .bind(&item_id)
    .bind(&lib_id)
    .execute(pool)
    .await
    .unwrap();

    (user_id, item_id)
}

#[tokio::test]
async fn insert_and_find_download() {
    let pool = test_support::test_pool().await;
    let (user_id, item_id) = setup(&pool).await;

    let now = 2000;
    let new_dl = NewDownload {
        user_id: user_id.clone(),
        media_item_id: item_id.clone(),
        device_id: "device-abc".into(),
        file_path: "/tmp/test.mp4".into(),
        file_size: 123456,
        created_at: now,
        expires_at: now + 86400,
    };

    let inserted = repo::insert(&pool, DownloadId::new(), &new_dl)
        .await
        .unwrap();
    assert_eq!(inserted.user_id, user_id);
    assert_eq!(inserted.media_item_id, item_id);
    assert_eq!(inserted.device_id, "device-abc");
    assert_eq!(inserted.file_size, 123456);

    let found = repo::find_by_id(&pool, inserted.id.clone()).await.unwrap();
    assert_eq!(found.id, inserted.id);
    assert_eq!(found.device_id, "device-abc");
}

#[tokio::test]
async fn find_by_id_not_found() {
    let pool = test_support::test_pool().await;
    let err = repo::find_by_id(&pool, DownloadId::new())
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::DownloadNotFound(_)));
}

#[tokio::test]
async fn find_active_by_user_and_device_filters_expired() {
    let pool = test_support::test_pool().await;
    let (user_id, item_id) = setup(&pool).await;

    // Active download.
    let active = NewDownload {
        user_id: user_id.clone(),
        media_item_id: item_id.clone(),
        device_id: "device-1".into(),
        file_path: "/tmp/active.mp4".into(),
        file_size: 100,
        created_at: 1000,
        expires_at: 5000,
    };
    repo::insert(&pool, DownloadId::new(), &active)
        .await
        .unwrap();

    // Expired download.
    let expired = NewDownload {
        user_id: user_id.clone(),
        media_item_id: item_id.clone(),
        device_id: "device-1".into(),
        file_path: "/tmp/expired.mp4".into(),
        file_size: 200,
        created_at: 1000,
        expires_at: 1500,
    };
    repo::insert(&pool, DownloadId::new(), &expired)
        .await
        .unwrap();

    // Different device — same user, should not appear.
    let other_device = NewDownload {
        user_id: user_id.clone(),
        media_item_id: item_id.clone(),
        device_id: "device-2".into(),
        file_path: "/tmp/other.mp4".into(),
        file_size: 300,
        created_at: 1000,
        expires_at: 5000,
    };
    repo::insert(&pool, DownloadId::new(), &other_device)
        .await
        .unwrap();

    let active = repo::find_active_by_user_and_device(&pool, user_id, "device-1", 2000)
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
    let pool = test_support::test_pool().await;
    let (user_id, item_id) = setup(&pool).await;

    // Two downloads on different devices.
    repo::insert(
        &pool,
        DownloadId::new(),
        &NewDownload {
            user_id: user_id.clone(),
            media_item_id: item_id.clone(),
            device_id: "device-a".into(),
            file_path: "/tmp/a.mp4".into(),
            file_size: 100,
            created_at: 1000,
            expires_at: 5000,
        },
    )
    .await
    .unwrap();

    repo::insert(
        &pool,
        DownloadId::new(),
        &NewDownload {
            user_id: user_id.clone(),
            media_item_id: item_id.clone(),
            device_id: "device-b".into(),
            file_path: "/tmp/b.mp4".into(),
            file_size: 200,
            created_at: 1000,
            expires_at: 5000,
        },
    )
    .await
    .unwrap();

    // Expired — should not appear.
    repo::insert(
        &pool,
        DownloadId::new(),
        &NewDownload {
            user_id: user_id.clone(),
            media_item_id: item_id.clone(),
            device_id: "device-c".into(),
            file_path: "/tmp/c.mp4".into(),
            file_size: 300,
            created_at: 1000,
            expires_at: 1500,
        },
    )
    .await
    .unwrap();

    let all = repo::find_active_by_user(&pool, user_id, 2000)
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
    let pool = test_support::test_pool().await;
    let (user_id, item_id) = setup(&pool).await;

    for i in 0..3 {
        let dl = NewDownload {
            user_id: user_id.clone(),
            media_item_id: item_id.clone(),
            device_id: "phone-1".into(),
            file_path: format!("/tmp/dl{}.mp4", i),
            file_size: 100 * (i + 1),
            created_at: 1000,
            expires_at: 5000,
        };
        repo::insert(&pool, DownloadId::new(), &dl).await.unwrap();
    }

    let count = repo::count_active_by_user_and_device(&pool, user_id.clone(), "phone-1", 2000)
        .await
        .unwrap();
    assert_eq!(count, 3);

    let count = repo::count_active_by_user_and_device(&pool, user_id, "phone-1", 6000)
        .await
        .unwrap();
    assert_eq!(count, 0, "all expired at time 6000");
}

#[tokio::test]
async fn delete_by_id_removes_row() {
    let pool = test_support::test_pool().await;
    let (user_id, item_id) = setup(&pool).await;

    let dl = NewDownload {
        user_id: user_id.clone(),
        media_item_id: item_id.clone(),
        device_id: "dev".into(),
        file_path: "/tmp/dl.mp4".into(),
        file_size: 100,
        created_at: 1000,
        expires_at: 5000,
    };
    let inserted = repo::insert(&pool, DownloadId::new(), &dl).await.unwrap();

    let deleted = repo::delete_by_id(&pool, inserted.id.clone())
        .await
        .unwrap();
    assert!(deleted);

    // Second delete should return false.
    let deleted_again = repo::delete_by_id(&pool, inserted.id.clone())
        .await
        .unwrap();
    assert!(!deleted_again);

    // Should not be found.
    let err = repo::find_by_id(&pool, inserted.id).await.unwrap_err();
    assert!(matches!(err, ModelError::DownloadNotFound(_)));
}

#[tokio::test]
async fn find_expired_returns_only_expired() {
    let pool = test_support::test_pool().await;
    let (user_id, item_id) = setup(&pool).await;

    let active = NewDownload {
        user_id: user_id.clone(),
        media_item_id: item_id.clone(),
        device_id: "dev".into(),
        file_path: "/tmp/active.mp4".into(),
        file_size: 100,
        created_at: 1000,
        expires_at: 5000,
    };
    repo::insert(&pool, DownloadId::new(), &active)
        .await
        .unwrap();

    let expired = NewDownload {
        user_id: user_id.clone(),
        media_item_id: item_id.clone(),
        device_id: "dev".into(),
        file_path: "/tmp/expired.mp4".into(),
        file_size: 200,
        created_at: 1000,
        expires_at: 1500,
    };
    repo::insert(&pool, DownloadId::new(), &expired)
        .await
        .unwrap();

    let expired_rows = repo::find_expired(&pool, 2000).await.unwrap();
    assert_eq!(expired_rows.len(), 1);
    assert_eq!(expired_rows[0].file_size, 200);
}
