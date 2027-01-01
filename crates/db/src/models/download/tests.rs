use super::*;
use crate::models::job::{self as job_repo, NewJob};
use crate::test_support::{TestDb, now_secs, seed_library, seed_media_item, seed_user, test_db};
use crate::{DownloadId, JobId, LibraryType, UserId};

async fn seeded_item(db: &TestDb) -> (crate::ItemId, UserId) {
    let lib = seed_library(&db.handle, "downloads", LibraryType::Movie, "").await;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("movie.mkv");
    std::fs::write(&path, b"source").expect("write source");
    let item = seed_media_item(&db.handle, &lib.id, &path.to_string_lossy()).await;
    let user = seed_user(&db.handle, "downloader", false).await;
    (item.id, user.id)
}

fn new_download(
    item_id: &crate::ItemId,
    user_id: &UserId,
    hash: &str,
    estimated_bytes: i64,
    created_at: i64,
) -> NewDownload {
    NewDownload {
        id: DownloadId::new(),
        user_id: user_id.clone(),
        media_item_id: item_id.clone(),
        job_id: None,
        device_id: None,
        device_label: Some("Chrome · Linux".to_owned()),
        requested_session_id: Some("session-1".to_owned()),
        tier_name: "720p".to_owned(),
        width: 1280,
        height: 720,
        video_bitrate_kbps: 2800,
        container: "mp4".to_owned(),
        video_codec: "h264".to_owned(),
        audio_codec: "aac".to_owned(),
        subtitle_track_id: None,
        hdr: false,
        delivered_mode: "sdr".to_owned(),
        rendition_hash: hash.to_owned(),
        estimated_bytes,
        created_at,
        expires_at: created_at + 86_400,
    }
}

#[tokio::test]
async fn insert_creates_an_unprepared_row() {
    let db = test_db().await;
    let (item, user) = seeded_item(&db).await;
    let now = now_secs();
    let download = insert(&db.handle, &new_download(&item, &user, "h1", 1_000, now))
        .await
        .expect("insert");

    assert_eq!(download.user_id, user);
    assert_eq!(download.media_item_id, item);
    assert_eq!(download.device_label.as_deref(), Some("Chrome · Linux"));
    assert!(!download.is_ready());
    assert!(download.file_path.is_none());
    assert_eq!(download.estimated_bytes, 1_000);

    let found = find_by_id(&db.pool, download.id.clone())
        .await
        .expect("find");
    assert_eq!(found, download);
}

#[tokio::test]
async fn active_list_excludes_expired_rows() {
    let db = test_db().await;
    let (item, user) = seeded_item(&db).await;
    let now = now_secs();
    let live = insert(&db.handle, &new_download(&item, &user, "h1", 1_000, now))
        .await
        .expect("live");
    let mut expired_new = new_download(&item, &user, "h2", 1_000, now - 100_000);
    expired_new.expires_at = now - 1;
    insert(&db.handle, &expired_new).await.expect("expired");

    let rows = find_active_by_user(
        &db.pool,
        user,
        now,
        true,
        None,
        mariner_types::PageWindow::default(),
    )
    .await
    .expect("list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, live.id);
}

#[tokio::test]
async fn ready_reuse_only_matches_a_live_ready_artifact() {
    let db = test_db().await;
    let (item, user) = seeded_item(&db).await;
    let now = now_secs();
    let download = insert(&db.handle, &new_download(&item, &user, "h1", 1_000, now))
        .await
        .expect("insert");

    // Unprepared rows never satisfy a reuse lookup.
    assert!(
        find_ready_for_rendition(&db.pool, &user, &item, "h1", now)
            .await
            .expect("lookup")
            .is_none()
    );

    mark_ready(
        &db.handle,
        &download.id,
        "/cache/file.mp4",
        900,
        now,
        now + 60,
    )
    .await
    .expect("mark ready");

    let ready = find_ready_for_rendition(&db.pool, &user, &item, "h1", now)
        .await
        .expect("lookup")
        .expect("ready hit");
    assert_eq!(ready.id, download.id);
    assert!(ready.is_ready());

    // Past expiry it is no longer reusable.
    assert!(
        find_ready_for_rendition(&db.pool, &user, &item, "h1", now + 61)
            .await
            .expect("lookup")
            .is_none()
    );
}

#[tokio::test]
async fn job_link_and_ready_stamp_round_trip() {
    let db = test_db().await;
    let (item, user) = seeded_item(&db).await;
    let now = now_secs();
    let download = insert(&db.handle, &new_download(&item, &user, "h1", 1_000, now))
        .await
        .expect("insert");
    let job = job_repo::insert(
        &db.handle,
        &NewJob {
            id: JobId::new(),
            kind: "download_transcode".to_owned(),
            subject: Some(item.to_string()),
            config: format!("{{\"download_id\":\"{}\"}}", download.id),
            priority: 0,
            available_at: now,
            max_attempts: 0,
            max_interruptions: 2,
            dedupe_key: Some("download:1".to_owned()),
            owner_user_id: Some(user.clone()),
            created_at: now,
        },
    )
    .await
    .expect("job");

    set_job_id(&db.handle, &download.id, &job.id)
        .await
        .expect("link");
    let linked = find_by_job_id(&db.pool, &job.id)
        .await
        .expect("find")
        .expect("linked");
    assert_eq!(linked.id, download.id);

    mark_ready(
        &db.handle,
        &download.id,
        "/cache/x.mp4",
        2_048,
        now,
        now + 3_600,
    )
    .await
    .expect("ready");
    let stored = find_by_id(&db.pool, download.id.clone())
        .await
        .expect("find");
    assert_eq!(stored.file_path.as_deref(), Some("/cache/x.mp4"));
    assert_eq!(stored.file_size, Some(2_048));
    assert_eq!(stored.ready_at, Some(now));
    assert_eq!(stored.expires_at, now + 3_600);
}

#[tokio::test]
async fn admission_sums_split_reserved_and_ready_bytes() {
    let db = test_db().await;
    let (item, user) = seeded_item(&db).await;
    let now = now_secs();
    let queued = insert(&db.handle, &new_download(&item, &user, "h1", 4_000, now))
        .await
        .expect("queued");
    let ready = insert(&db.handle, &new_download(&item, &user, "h2", 3_000, now))
        .await
        .expect("ready");
    mark_ready(
        &db.handle,
        &ready.id,
        "/cache/y.mp4",
        5_000,
        now,
        now + 3_600,
    )
    .await
    .expect("ready");

    assert_eq!(reserved_bytes(&db.pool, now).await.unwrap(), 4_000);
    assert_eq!(
        reserved_bytes_for_user(&db.pool, &user, now).await.unwrap(),
        4_000
    );
    // Actual size wins once known.
    assert_eq!(
        ready_bytes_for_user(&db.pool, &user, now).await.unwrap(),
        5_000
    );
    assert_eq!(count_active(&db.pool, now).await.unwrap(), 2);

    // An expired reservation no longer counts.
    assert_eq!(reserved_bytes(&db.pool, now + 100_000).await.unwrap(), 0);
    let _ = queued;
}

#[tokio::test]
async fn delete_and_orphan_lookup() {
    let db = test_db().await;
    let (item, user) = seeded_item(&db).await;
    let now = now_secs();
    let orphan = insert(
        &db.handle,
        &new_download(&item, &user, "h1", 1_000, now - 7_200),
    )
    .await
    .expect("orphan");
    let normal = insert(&db.handle, &new_download(&item, &user, "h2", 1_000, now))
        .await
        .expect("normal");

    let found = find_orphans(&db.pool, now - 3_600).await.expect("orphans");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, orphan.id);

    assert!(
        delete_by_id(&db.handle, normal.id.clone())
            .await
            .expect("delete")
    );
    assert!(find_by_id(&db.pool, normal.id).await.is_err());
}

#[tokio::test]
async fn admin_list_joins_the_owner_name() {
    let db = test_db().await;
    let (item, user) = seeded_item(&db).await;
    let now = now_secs();
    insert(&db.handle, &new_download(&item, &user, "h1", 1_000, now))
        .await
        .expect("insert");

    let rows = list_all(&db.pool, mariner_types::PageWindow::default())
        .await
        .expect("list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].username, "downloader");
    assert_eq!(rows[0].user_id, user);
}

#[tokio::test]
async fn a_terminal_job_releases_its_reservation() {
    use crate::write_actor::{SqlValue, TableName, WritePriority};

    let db = test_db().await;
    let (item, user) = seeded_item(&db).await;
    let now = now_secs();
    let job_id = JobId::new();
    job_repo::insert(
        &db.handle,
        &NewJob {
            id: job_id.clone(),
            kind: "download_transcode".to_owned(),
            subject: None,
            config: "{}".to_owned(),
            priority: 0,
            available_at: now,
            max_attempts: 0,
            max_interruptions: 2,
            dedupe_key: None,
            owner_user_id: Some(user.clone()),
            created_at: now,
        },
    )
    .await
    .expect("insert job");
    let mut row = new_download(&item, &user, "terminal", 4_096, now);
    row.job_id = Some(job_id.clone());
    insert(&db.handle, &row).await.expect("insert download");

    assert_eq!(reserved_bytes(&db.pool, now).await.expect("sum"), 4_096);
    assert_eq!(
        reserved_bytes_for_user(&db.pool, &user, now)
            .await
            .expect("user sum"),
        4_096
    );

    db.handle
        .update(
            WritePriority::Low,
            TableName::Jobs,
            vec!["status"],
            vec![SqlValue::text("cancelled")],
            vec!["id"],
            vec![SqlValue::text(job_id.to_string())],
        )
        .await
        .expect("cancel job");

    assert_eq!(
        reserved_bytes(&db.pool, now).await.expect("sum"),
        0,
        "a cancelled job can never produce an artifact"
    );
    assert_eq!(
        reserved_bytes_for_user(&db.pool, &user, now)
            .await
            .expect("user sum"),
        0
    );
}

#[tokio::test]
async fn a_live_download_keeps_its_terminal_job_from_being_pruned() {
    let db = test_db().await;
    let (item, user) = seeded_item(&db).await;
    let now = now_secs();

    let job = job_repo::insert(
        &db.handle,
        &NewJob {
            id: JobId::new(),
            kind: "download_transcode".to_owned(),
            subject: None,
            config: "{}".to_owned(),
            priority: 0,
            available_at: now,
            max_attempts: 0,
            max_interruptions: 2,
            dedupe_key: None,
            owner_user_id: Some(user.clone()),
            created_at: now,
        },
    )
    .await
    .expect("insert job");
    job_repo::cancel_queued(&db.handle, &job.id, now)
        .await
        .expect("cancel job");

    let mut row = new_download(&item, &user, "h1", 1_000, now);
    row.job_id = Some(job.id.clone());
    let download = insert(&db.handle, &row).await.expect("insert download");

    // A job still referenced by an artifact is not pruned.
    let pruned = job_repo::prune_terminal(&db.handle, now + 10_000, 100)
        .await
        .expect("prune");
    assert_eq!(pruned, 0, "referenced job must survive retention");
    assert!(
        job_repo::find_by_id(&db.pool, &job.id)
            .await
            .expect("find")
            .is_some()
    );

    // Once the artifact is gone the job is collectable.
    delete_by_id(&db.handle, download.id).await.expect("delete");
    let pruned = job_repo::prune_terminal(&db.handle, now + 10_000, 100)
        .await
        .expect("prune");
    assert_eq!(pruned, 1);
}
