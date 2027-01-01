//! Download service authorization and passthrough tests.

use super::*;
use crate::LibraryType;
use crate::events::DomainEvent;
use crate::parental::ContentRestriction;
use crate::services::SubtitleService;
use crate::services::{CancelToken, JobContext, JobOrigin, ProgressReporter};
use crate::test_support::{
    TestDb, insert_media_metadata, now_secs, seed_library, seed_media_item, seed_user, test_db,
};
use crate::{DownloadId, ItemId, JobId, UserId};
use mariner_db::models::download::{self, NewDownload};
use mariner_db::models::media_item;
use mariner_db::models::media_metadata::NewMediaMetadata;

async fn seed_item(db: &TestDb, name: &str, rating: Option<&str>) -> (ItemId, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(format!("{name}.mkv"));
    std::fs::write(&path, b"source bytes").expect("write");
    let lib = seed_library(&db.handle, &format!("dl_{name}"), LibraryType::Movie, "").await;
    let item = seed_media_item(&db.handle, &lib.id, &path.to_string_lossy()).await;
    let now = now_secs();
    insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title(name)
            .content_rating(rating.map(str::to_owned))
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("metadata"),
    )
    .await
    .expect("insert metadata");
    (item.id, dir)
}

fn service(db: &TestDb) -> DownloadService {
    DownloadService::new(
        db.pool.clone(),
        std::path::PathBuf::from("/tmp/dl-tests"),
        3_600,
    )
    .with_write_actor(db.handle.clone())
}

fn actor(user_id: UserId, is_admin: bool) -> DownloadActor {
    DownloadActor {
        user_id,
        is_admin,
        device_id: None,
        session_id: None,
    }
}

#[tokio::test]
async fn request_download_enforces_the_content_restriction() {
    let db = test_db().await;
    let (item_id, _dir) = seed_item(&db, "rated", Some("R")).await;
    let user = seed_user(&db.handle, "viewer", false).await;
    let service = service(&db);
    let restriction = ContentRestriction::from_max_rating("PG-13");

    let error = service
        .request_download(
            &actor(user.id, false),
            item_id,
            Some(&restriction),
            DownloadRequest::default(),
        )
        .await
        .expect_err("over-rating items are a 404");
    assert!(matches!(error, DownloadServiceError::ItemNotFound(_)));
}

#[tokio::test]
async fn original_file_serves_the_source_metadata() {
    let db = test_db().await;
    let (item_id, dir) = seed_item(&db, "passthrough", None).await;
    let user = seed_user(&db.handle, "admin", true).await;
    let service = service(&db);

    let served = service
        .original_file(&actor(user.id, true), item_id, None)
        .await
        .expect("passthrough");
    assert_eq!(served.filename, "passthrough.mkv");
    assert_eq!(served.content_type, "video/x-matroska");
    assert_eq!(served.file_path, dir.path().join("passthrough.mkv"));
    assert_eq!(served.file_size, b"source bytes".len() as i64);
}

#[tokio::test]
async fn options_offer_the_ladder_the_original_and_codecs() {
    let db = test_db().await;
    let (item_id, _dir) = seed_item(&db, "options", None).await;
    let user = seed_user(&db.handle, "admin", true).await;
    let service = service(&db);

    let options = service
        .options(item_id, None, Some((&user.id, true)))
        .await
        .expect("options");
    assert!(!options.tiers.is_empty());
    let original = options.original.expect("original metadata");
    assert_eq!(original.filename, "options.mkv");
    assert!(
        options
            .codecs
            .iter()
            .any(|codec| codec.video_codec == "h264")
    );
}

// Prepared copies: queue hand-off, admission, dedupe

use crate::services::{ExecutorRegistry, Job, JobOutcome, QueueConfig, QueuePolicy, QueueService};
use mariner_db::models::technical_info;
use mariner_media::probe::ProbedTechnicalInfo;

fn queue_with(db: &TestDb) -> QueueService {
    // A stand-in handler: these tests assert the hand-off, not the encode.
    let executor = Job::new(super::JOB_KIND, "Download preparation")
        .queue(QueuePolicy::new())
        .on(|_ctx| async { Ok(JobOutcome::default()) })
        .executor();
    QueueService::new(db.pool.clone(), ExecutorRegistry::from_jobs(vec![executor]))
        .with_write_actor(db.handle.clone())
        .with_config(QueueConfig {
            max_concurrent: 2,
            retry_base_seconds: 0,
        })
}

fn offline_limits() -> DownloadLimits {
    // Hermetic admission: no free-space floor, no global budget.
    DownloadLimits {
        min_free_bytes: 0,
        max_cache_bytes: 0,
        ..DownloadLimits::default()
    }
}

async fn seed_probed_item(db: &TestDb, name: &str) -> (ItemId, tempfile::TempDir) {
    let (item_id, dir) = seed_item(db, name, None).await;
    let probed = ProbedTechnicalInfo {
        container: Some("matroska".to_owned()),
        video_codec: Some("h264".to_owned()),
        audio_codec: Some("aac".to_owned()),
        resolution_width: Some(1920),
        resolution_height: Some(1080),
        duration_seconds: Some(120.0),
        ..ProbedTechnicalInfo::default()
    };
    technical_info::store_probe_result(&db.pool, &db.handle, item_id.clone(), &probed)
        .await
        .expect("store probe");
    (item_id, dir)
}

#[tokio::test]
async fn request_download_queues_one_job_and_dedupes() {
    let db = test_db().await;
    let (item_id, _dir) = seed_probed_item(&db, "queued").await;
    let user = seed_user(&db.handle, "queuer", false).await;
    let service = service(&db)
        .with_limits(offline_limits())
        .with_queue(queue_with(&db));

    let first = service
        .request_download(
            &actor(user.id.clone(), true),
            item_id.clone(),
            None,
            DownloadRequest::default(),
        )
        .await
        .expect("enqueue");
    assert_eq!(
        status_of(&first.download, first.job.as_ref()),
        DownloadStatus::Queued
    );
    let job = first.job.clone().expect("a job is queued");
    assert_eq!(first.download.job_id.as_ref(), Some(&job.id));
    assert_eq!(first.download.width, 1280);
    assert_eq!(first.download.height, 720);

    let second = service
        .request_download(
            &actor(user.id.clone(), true),
            item_id,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect("dedupe");
    assert_eq!(second.download.id, first.download.id);
    assert_eq!(second.job.expect("job").id, job.id);

    let rows = download::find_active_by_user(
        &db.pool,
        user.id,
        now_secs(),
        true,
        None,
        mariner_types::PageWindow::default(),
    )
    .await
    .expect("rows");
    assert_eq!(rows.len(), 1, "one row per dedupe key");
}

#[tokio::test]
async fn admission_refuses_over_the_per_user_cap_without_leaving_a_row() {
    let db = test_db().await;
    let (item_id, _dir) = seed_probed_item(&db, "cap").await;
    let user = seed_user(&db.handle, "capped", false).await;
    let service = service(&db)
        .with_limits(DownloadLimits {
            max_bytes_per_user: 1,
            ..offline_limits()
        })
        .with_queue(queue_with(&db));

    let error = service
        .request_download(
            &actor(user.id.clone(), true),
            item_id,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect_err("the estimate exceeds a one-byte cap");
    assert!(matches!(error, DownloadServiceError::UserQuotaExceeded(_)));

    let rows = download::find_active_by_user(
        &db.pool,
        user.id.clone(),
        now_secs(),
        true,
        None,
        mariner_types::PageWindow::default(),
    )
    .await
    .expect("rows");
    assert!(rows.is_empty(), "a refused request must not leave a row");
}

#[tokio::test]
async fn a_zero_per_user_cap_means_unlimited() {
    let db = test_db().await;
    let (item_id, _dir) = seed_probed_item(&db, "uncapped").await;
    let user = seed_user(&db.handle, "uncapped", false).await;
    let service = service(&db)
        .with_limits(DownloadLimits {
            max_bytes_per_user: 0,
            ..offline_limits()
        })
        .with_queue(queue_with(&db));

    let view = service
        .request_download(
            &actor(user.id, true),
            item_id,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect("0 is documented as unlimited");
    assert!(view.download.estimated_bytes > 0);
}

#[tokio::test]
async fn the_cache_budget_evicts_the_oldest_ready_copy() {
    use mariner_db::models::download::{self as download_repo, NewDownload};

    let db = test_db().await;
    let (item_id, _dir) = seed_probed_item(&db, "evict").await;
    let user = seed_user(&db.handle, "evictor", true).await;
    let cache = tempfile::tempdir().expect("cache dir");
    let service = DownloadService::new(db.pool.clone(), cache.path().to_path_buf(), 86_400)
        .with_write_actor(db.handle.clone())
        .with_limits(DownloadLimits {
            max_cache_bytes: 150,
            min_free_bytes: 0,
            ..DownloadLimits::default()
        });

    let now = now_secs();
    let mut ids = Vec::new();
    for (index, size) in [100_i64, 100].into_iter().enumerate() {
        let id = DownloadId::new();
        let path = cache.path().join(format!("{id}.mp4"));
        std::fs::write(&path, vec![0_u8; usize::try_from(size).expect("size")]).expect("write");
        download_repo::insert(
            &db.handle,
            &NewDownload {
                id: id.clone(),
                user_id: user.id.clone(),
                media_item_id: item_id.clone(),
                job_id: None,
                device_id: None,
                device_label: None,
                requested_session_id: None,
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
                rendition_hash: format!("evict-{index}"),
                estimated_bytes: size,
                created_at: now,
                expires_at: now + 86_400,
            },
        )
        .await
        .expect("insert");
        download_repo::mark_ready(
            &db.handle,
            &id,
            &path.to_string_lossy(),
            size,
            now - 10 + i64::try_from(index).expect("index"),
            now + 86_400,
        )
        .await
        .expect("mark ready");
        ids.push((id, path));
    }

    let removed = service.cleanup_expired().await.expect("cleanup");
    assert!(removed >= 1, "the budget forces one eviction");
    assert!(!ids[0].1.exists(), "the oldest artifact was evicted");
    assert!(ids[1].1.exists(), "the newer artifact survives");
    let rows = download_repo::find_active_by_user(
        &db.pool,
        user.id,
        now,
        true,
        None,
        mariner_types::PageWindow::default(),
    )
    .await
    .expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, ids[1].0);
}

#[tokio::test]
async fn zero_ttl_means_never_expire() {
    let db = test_db().await;
    let forever = DownloadService::new(db.pool.clone(), std::path::PathBuf::from("/tmp/dl"), 0);
    assert_eq!(
        forever.expires_at(1_000),
        i64::MAX,
        "0 = never clean up, not 'expire immediately'"
    );

    let timed = DownloadService::new(db.pool.clone(), std::path::PathBuf::from("/tmp/dl"), 3_600);
    assert_eq!(timed.expires_at(1_000), 4_600);
}

#[tokio::test]
async fn a_deleted_download_does_not_block_requesting_it_again() {
    use mariner_db::models::job::{self as job_store, NewJob};
    use mariner_db::write_actor::{SqlValue, TableName, WritePriority};

    let db = test_db().await;
    let (item_id, _dir) = seed_probed_item(&db, "redownload").await;
    let user = seed_user(&db.handle, "redownloader", true).await;
    let cache = tempfile::tempdir().expect("cache");
    let service = DownloadService::new(db.pool.clone(), cache.path().to_path_buf(), 86_400)
        .with_limits(offline_limits())
        .with_queue(queue_with(&db))
        .with_write_actor(db.handle.clone());

    let item = media_item::find_by_id(&db.pool, item_id.clone())
        .await
        .expect("item");
    let rendition = service
        .build_rendition(&item, &DownloadRequest::default())
        .await
        .expect("rendition");
    let hash = rendition.hash();
    let dedupe = format!("download:{}:{}:{}", user.id, item_id, hash);
    let now = now_secs();

    // A completed, now-historical job that still carries the dedupe key.
    let old_job = job_store::insert(
        &db.handle,
        &NewJob {
            id: JobId::new(),
            kind: JOB_KIND.to_owned(),
            subject: Some(item_id.to_string()),
            config: "{\"download_id\":\"stale\"}".to_owned(),
            priority: 0,
            available_at: now,
            max_attempts: 0,
            max_interruptions: 2,
            dedupe_key: Some(dedupe),
            owner_user_id: Some(user.id.clone()),
            created_at: now,
        },
    )
    .await
    .expect("job");
    db.handle
        .update(
            WritePriority::Low,
            TableName::Jobs,
            vec!["status"],
            vec![SqlValue::text("succeeded")],
            vec!["id"],
            vec![SqlValue::text(old_job.id.to_string())],
        )
        .await
        .expect("mark succeeded");

    let download_id = DownloadId::new();
    let file = cache.path().join(format!("{download_id}.mp4"));
    std::fs::write(&file, b"old bytes").expect("write");
    download::insert(
        &db.handle,
        &NewDownload {
            id: download_id.clone(),
            user_id: user.id.clone(),
            media_item_id: item_id.clone(),
            job_id: Some(old_job.id.clone()),
            device_id: None,
            device_label: None,
            requested_session_id: None,
            tier_name: rendition.tier.name.to_owned(),
            width: i64::from(rendition.tier.width),
            height: i64::from(rendition.tier.height),
            video_bitrate_kbps: i64::from(rendition.tier.video_bitrate_kbps),
            container: rendition.container.to_owned(),
            video_codec: rendition.video_codec.to_owned(),
            audio_codec: rendition.audio_codec.to_owned(),
            subtitle_track_id: None,
            hdr: false,
            delivered_mode: "sdr".to_owned(),
            rendition_hash: hash,
            estimated_bytes: 1_024,
            created_at: now,
            expires_at: now + 86_400,
        },
    )
    .await
    .expect("download row");
    download::mark_ready(
        &db.handle,
        &download_id,
        &file.to_string_lossy(),
        9,
        now,
        now + 86_400,
    )
    .await
    .expect("mark ready");

    service
        .delete_download(user.id.clone(), download_id)
        .await
        .expect("delete");
    assert!(
        download::find_active_by_user(
            &db.pool,
            user.id.clone(),
            now,
            true,
            None,
            mariner_types::PageWindow::default()
        )
        .await
        .expect("rows")
        .is_empty()
    );

    let view = service
        .request_download(
            &actor(user.id.clone(), true),
            item_id,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect("re-download after delete");

    assert_ne!(
        view.job.as_ref().expect("new job").id,
        old_job.id,
        "a terminal job must not coalesce a new request"
    );
    assert_eq!(
        download::find_active_by_user(
            &db.pool,
            user.id,
            now,
            true,
            None,
            mariner_types::PageWindow::default()
        )
        .await
        .expect("rows")
        .len(),
        1
    );
}

// Live hints (`download.updated`)

/// Records every owner-scoped download hint published on the bus.
#[derive(Clone)]
struct DownloadRecorder {
    seen: std::sync::Arc<std::sync::Mutex<Vec<crate::events::DownloadUpdated>>>,
}

impl DownloadRecorder {
    fn new() -> (
        Self,
        std::sync::Arc<std::sync::Mutex<Vec<crate::events::DownloadUpdated>>>,
    ) {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        (Self { seen: seen.clone() }, seen)
    }
}

#[async_trait::async_trait]
impl crate::events::EventSubscriber for DownloadRecorder {
    fn interested_in(&self, event: &dyn crate::events::DomainEvent) -> bool {
        event.event_name() == crate::events::DownloadUpdated::EVENT_NAME
    }

    async fn handle(&self, event: &dyn crate::events::DomainEvent) {
        let concrete = event
            .as_any()
            .downcast_ref::<crate::events::DownloadUpdated>()
            .expect("only download hints are recorded");
        self.seen.lock().unwrap().push(concrete.clone());
    }
}

fn recording_service(
    db: &TestDb,
) -> (
    DownloadService,
    std::sync::Arc<std::sync::Mutex<Vec<crate::events::DownloadUpdated>>>,
) {
    let (recorder, seen) = DownloadRecorder::new();
    let mut bus = crate::events::EventBus::new();
    bus.subscribe(recorder);
    let service = service(db)
        .with_limits(offline_limits())
        .with_queue(queue_with(db))
        .with_events(bus);
    (service, seen)
}

#[tokio::test]
async fn request_download_announces_queued_to_the_owner() {
    let db = test_db().await;
    let (item_id, _dir) = seed_probed_item(&db, "announce-request").await;
    let user = seed_user(&db.handle, "announcer", false).await;
    let (service, seen) = recording_service(&db);

    let view = service
        .request_download(
            &actor(user.id.clone(), true),
            item_id,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect("enqueue");

    let events = seen.lock().unwrap();
    assert_eq!(events.len(), 1, "one hint per admission");
    let event = &events[0];
    assert_eq!(event.download_id, view.download.id);
    assert_eq!(event.status, "queued");
    assert_eq!(event.owner, user.id);
    assert_eq!(event.file_size, None);
    assert_eq!(event.error, None);
    assert_eq!(
        event.audience(),
        crate::events::EventAudience::User(user.id.clone()),
        "a download hint is owner-scoped, never admin/authenticated-wide"
    );
}

#[tokio::test]
async fn a_failed_preparation_announces_failed_to_the_owner() {
    let db = test_db().await;
    let (item_id, dir) = seed_probed_item(&db, "announce-failed").await;
    let user = seed_user(&db.handle, "failed-owner", false).await;
    let (service, seen) = recording_service(&db);

    let view = service
        .request_download(
            &actor(user.id.clone(), true),
            item_id,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect("enqueue");
    let job = view.job.expect("job");
    drop(dir); // the source vanishes before the handler can read it

    let error = service
        .run_job(JobContext {
            origin: JobOrigin::Queued(job.id),
            subject: None,
            config: serde_json::json!({}),
            now: now_secs(),
            progress: ProgressReporter::noop(),
            cancel: CancelToken::new(),
        })
        .await
        .expect_err("missing source");

    let events = seen.lock().unwrap();
    assert_eq!(events.len(), 2, "queued, then failed");
    let terminal = events.last().expect("terminal hint");
    assert_eq!(terminal.download_id, view.download.id);
    assert_eq!(terminal.status, "failed");
    assert_eq!(terminal.owner, user.id);
    let reason = terminal.error.as_deref().expect("owner-visible reason");
    assert_eq!(reason, error.to_string());
    assert_eq!(reason, "the source file is no longer available");
    assert!(!reason.contains("announce-failed"), "{reason}");
}

#[tokio::test]
async fn deleting_a_download_announces_the_row_is_gone() {
    let db = test_db().await;
    let (item_id, _dir) = seed_probed_item(&db, "announce-delete").await;
    let user = seed_user(&db.handle, "delete-owner", false).await;
    let (service, seen) = recording_service(&db);

    let view = service
        .request_download(
            &actor(user.id.clone(), true),
            item_id,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect("enqueue");
    seen.lock().unwrap().clear();

    service
        .delete_download(user.id.clone(), view.download.id.clone())
        .await
        .expect("delete");

    let events = seen.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].download_id, view.download.id);
    assert_eq!(
        events[0].status, "cancelled",
        "the terminal vocabulary marks the row gone as cancelled"
    );
    assert_eq!(events[0].owner, user.id);
}

#[test]
fn status_from_parts_covers_every_lifecycle_edge() {
    use crate::JobStatus;
    use crate::WaitingReason;

    assert_eq!(
        status_from_parts(true, Some(JobStatus::Failed), None),
        DownloadStatus::Ready,
        "a ready artifact wins over a job verdict"
    );
    assert_eq!(
        status_from_parts(
            false,
            Some(JobStatus::Queued),
            Some(WaitingReason::PlaybackActive)
        ),
        DownloadStatus::Waiting
    );
    assert_eq!(
        status_from_parts(false, Some(JobStatus::Queued), None),
        DownloadStatus::Queued
    );
    assert_eq!(
        status_from_parts(false, Some(JobStatus::Running), None),
        DownloadStatus::Preparing
    );
    assert_eq!(
        status_from_parts(false, Some(JobStatus::Failed), None),
        DownloadStatus::Failed
    );
    assert_eq!(
        status_from_parts(false, Some(JobStatus::Cancelled), None),
        DownloadStatus::Cancelled
    );
    assert_eq!(
        status_from_parts(false, None, None),
        DownloadStatus::Queued,
        "an unlinked row reads as queued"
    );
}

#[tokio::test]
async fn listing_filters_grants_and_both_ratings_before_offset_and_lookahead() {
    let db = test_db().await;
    let (allowed, _allowed_dir) = seed_item(&db, "allowed", Some("G")).await;
    let (blocked, _blocked_dir) = seed_item(&db, "blocked", Some("R")).await;
    let (denied, _dir) = seed_item(&db, "ungranted", Some("G")).await;
    let tv = seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
    let show =
        crate::test_support::seed_tv_show(&db.handle, &tv.id, "Restricted", Some("TV-MA")).await;
    let season = crate::test_support::seed_tv_season(&db.handle, &show.id, 1).await;
    let episode = crate::test_support::seed_media_item_with(
        &db.handle,
        &tv.id,
        "/tv/Restricted/S01E01.mkv",
        crate::test_support::SeedMediaItemOptions {
            season_id: Some(season.id),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    let user = seed_user(&db.handle, "rating-list", false).await;
    for id in [&allowed, &blocked, &episode.id] {
        let item = media_item::find_by_id(&db.pool, id.clone()).await.unwrap();
        mariner_db::models::user_library::grant(&db.handle, user.id.clone(), item.library_id)
            .await
            .unwrap();
    }
    let now = now_secs();

    for (index, (item_id, hash)) in [
        (denied, "ungranted"),
        (allowed.clone(), "first"),
        (episode.id, "episode"),
        (allowed.clone(), "second"),
        (allowed, "third"),
        (blocked, "blocked"),
    ]
    .into_iter()
    .enumerate()
    {
        download::insert(
            &db.handle,
            &NewDownload {
                id: DownloadId::new(),
                user_id: user.id.clone(),
                media_item_id: item_id,
                job_id: None,
                device_id: None,
                device_label: None,
                requested_session_id: None,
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
                estimated_bytes: 1_024,
                created_at: now - index as i64,
                expires_at: now + 86_400,
            },
        )
        .await
        .expect("insert");
    }

    let restriction = ContentRestriction::from_max_rating("PG-13");
    let service = service(&db);
    for (offset, expected, more) in [
        (0, vec!["first", "second"], true),
        (2, vec!["third"], false),
        (3, vec![], false),
    ] {
        let rows = service
            .list_for_user(
                user.id.clone(),
                Some(&restriction),
                false,
                crate::PageWindow::new(offset, 2),
            )
            .await
            .unwrap();
        // The third visible row signals continuation, but is never enriched.
        assert!(rows.items.len() <= 2);
        assert_eq!(rows.info.has_more, more);
        assert_eq!(
            rows.items
                .iter()
                .map(|r| r.download.rendition_hash.as_str())
                .collect::<Vec<_>>(),
            expected
        );
    }
    for (admin, expected) in [(false, 5), (true, 6)] {
        let rows = service
            .list_for_user(user.id.clone(), None, admin, crate::PageWindow::default())
            .await
            .unwrap();
        assert_eq!(rows.items.len(), expected);
    }
}

#[tokio::test]
async fn admission_refuses_over_the_global_cache_budget() {
    let db = test_db().await;
    let (item_id, _dir) = seed_probed_item(&db, "budget").await;
    let user = seed_user(&db.handle, "budgeted", false).await;
    let service = service(&db)
        .with_limits(DownloadLimits {
            max_cache_bytes: 1,
            ..offline_limits()
        })
        .with_queue(queue_with(&db));

    let error = service
        .request_download(
            &actor(user.id, true),
            item_id,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect_err("a byte-sized budget cannot hold the minimum estimate");
    assert!(matches!(error, DownloadServiceError::StorageFull(_)));
}

#[tokio::test]
async fn completion_refuses_an_artifact_over_the_per_user_cap() {
    let db = test_db().await;
    let user = seed_user(&db.handle, "post-cap", false).await;
    let service = service(&db).with_limits(DownloadLimits {
        max_bytes_per_user: 1_000,
        ..offline_limits()
    });

    let error = service
        .check_completed_size(&user.id, 2_000, now_secs())
        .await
        .expect_err("the finished size exceeds the cap");
    assert!(matches!(error, DownloadServiceError::UserQuotaExceeded(_)));
}

#[tokio::test]
async fn request_download_caps_in_flight_per_account_but_still_dedupes() {
    let db = test_db().await;
    let user = seed_user(&db.handle, "inflight", false).await;
    let service = service(&db)
        .with_limits(offline_limits())
        .with_queue(queue_with(&db));

    // Default cap is four; keep the temp dirs alive so each item stays present.
    let mut items = Vec::new();
    for name in ["one", "two", "three", "four"] {
        let (item_id, dir) = seed_probed_item(&db, name).await;
        service
            .request_download(
                &actor(user.id.clone(), true),
                item_id.clone(),
                None,
                DownloadRequest::default(),
            )
            .await
            .expect("enqueue under the cap");
        items.push((item_id, dir));
    }

    let (fifth, _fifth_dir) = seed_probed_item(&db, "five").await;
    let error = service
        .request_download(
            &actor(user.id.clone(), true),
            fifth,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect_err("a fifth in-flight request must be rejected");
    assert!(matches!(
        error,
        DownloadServiceError::TooManyActiveDownloads
    ));

    // The cap is admission-only: an existing copy is still returned.
    let repeated = service
        .request_download(
            &actor(user.id.clone(), true),
            items[0].0.clone(),
            None,
            DownloadRequest::default(),
        )
        .await
        .expect("dedupe is allowed at the cap");
    assert!(repeated.job.is_some());
}

#[tokio::test]
async fn a_missing_source_is_reported_without_the_server_path() {
    let db = test_db().await;
    let (item_id, dir) = seed_probed_item(&db, "vanished").await;
    let user = seed_user(&db.handle, "missing-source", false).await;
    let service = service(&db)
        .with_limits(offline_limits())
        .with_queue(queue_with(&db));

    let view = service
        .request_download(
            &actor(user.id, true),
            item_id,
            None,
            DownloadRequest::default(),
        )
        .await
        .expect("enqueue");
    let job = view.job.expect("job");
    // Remove the source file; the handler must fail before any encode.
    drop(dir);

    let error = service
        .run_job(JobContext {
            origin: JobOrigin::Queued(job.id),
            subject: None,
            config: serde_json::json!({}),
            now: now_secs(),
            progress: ProgressReporter::noop(),
            cancel: CancelToken::new(),
        })
        .await
        .expect_err("missing source");

    let message = error.to_string();
    assert_eq!(message, "the source file is no longer available");
    assert!(!message.contains("vanished.mkv"), "{message}");
    assert!(!message.contains("tmp"), "{message}");
}

/// End-to-end prepared-copy job with an embedded generated PGS track: the
/// handler resolves the bitmap stream and burns it into the output frames, and
/// text subtitle resolution still returns its materialized file path.
#[tokio::test]
async fn prepared_copy_burns_generated_pgs_bitmap_and_text_burn_still_resolves() {
    use crate::{NewSubtitle, SubtitleSource};
    use mariner_db::models::job::{self as job_store, NewJob};
    use mariner_db::models::subtitle as subtitle_repo;

    let db = test_db().await;
    let fixture = tempfile::tempdir().expect("fixture dir");
    let Some(input) = crate::test_support::generate_pgs_sample_video(fixture.path()).await else {
        return;
    };
    let lib = seed_library(&db.handle, "dl_pgs", LibraryType::Movie, "").await;
    let item = seed_media_item(&db.handle, &lib.id, &input.to_string_lossy()).await;
    let now = now_secs();
    technical_info::store_probe_result(
        &db.pool,
        &db.handle,
        item.id.clone(),
        &ProbedTechnicalInfo {
            container: Some("matroska".to_owned()),
            video_codec: Some("h264".to_owned()),
            audio_codec: Some("aac".to_owned()),
            resolution_width: Some(320),
            resolution_height: Some(240),
            duration_seconds: Some(3.0),
            ..ProbedTechnicalInfo::default()
        },
    )
    .await
    .expect("store probe");

    let base = NewSubtitle {
        media_item_id: item.id.clone(),
        language: Some("eng".to_owned()),
        title: None,
        format: "hdmv_pgs_subtitle".to_owned(),
        source: SubtitleSource::Embedded,
        forced: false,
        is_default: false,
        hearing_impaired: false,
        track_index: Some(2),
        file_path: None,
        converted_path: None,
        provider: None,
        provider_file_id: None,
        created_at: now,
        updated_at: now,
    };
    subtitle_repo::insert_or_ignore(&db.handle, &base)
        .await
        .expect("pgs row");
    let srt_path = fixture.path().join("pgs_sample.srt");
    std::fs::write(&srt_path, b"1\n00:00:01,000 --> 00:00:02,000\nHello\n\n").expect("write srt");
    subtitle_repo::insert_or_ignore(
        &db.handle,
        &NewSubtitle {
            format: "srt".to_owned(),
            source: SubtitleSource::External,
            track_index: None,
            file_path: Some(srt_path.to_string_lossy().into_owned()),
            ..base
        },
    )
    .await
    .expect("srt row");
    let rows = subtitle_repo::find_by_media_item_id(&db.pool, item.id.clone())
        .await
        .expect("rows");
    let pgs_id = rows
        .iter()
        .find(|r| r.format == "hdmv_pgs_subtitle")
        .expect("pgs track")
        .id
        .clone();
    let srt_id = rows
        .iter()
        .find(|r| r.format == "srt")
        .expect("srt track")
        .id
        .clone();

    let user = seed_user(&db.handle, "pgs-downloader", false).await;
    let cache = tempfile::tempdir().expect("cache dir");
    let subtitle_service = SubtitleService::with_runner_and_cache_dir(
        db.pool.clone(),
        std::sync::Arc::new(crate::RecordingSubtitleRunner::default()),
        cache.path().join("subs"),
    )
    .with_write_actor(db.handle.clone())
    .with_pre_extract(false);
    let service = DownloadService::new(db.pool.clone(), cache.path().to_path_buf(), 3_600)
        .with_write_actor(db.handle.clone())
        .with_subtitle_service(subtitle_service)
        .with_limits(DownloadLimits {
            min_free_bytes: 0,
            max_cache_bytes: 0,
            max_bytes_per_user: 0,
            ..DownloadLimits::default()
        });

    let job_id = JobId::new();
    let download_id = DownloadId::new();
    job_store::insert(
        &db.handle,
        &NewJob {
            id: job_id.clone(),
            kind: JOB_KIND.to_owned(),
            subject: Some(item.id.to_string()),
            config: serde_json::json!({ "download_id": download_id.to_string() }).to_string(),
            priority: 0,
            available_at: now,
            max_attempts: 1,
            max_interruptions: 2,
            dedupe_key: None,
            owner_user_id: Some(user.id.clone()),
            created_at: now,
        },
    )
    .await
    .expect("job row");
    download::insert(
        &db.handle,
        &NewDownload {
            id: download_id.clone(),
            user_id: user.id.clone(),
            media_item_id: item.id.clone(),
            job_id: Some(job_id.clone()),
            device_id: None,
            device_label: None,
            requested_session_id: None,
            tier_name: "source".to_owned(),
            width: 320,
            height: 240,
            video_bitrate_kbps: 400,
            container: "mp4".to_owned(),
            video_codec: "h264".to_owned(),
            audio_codec: "aac".to_owned(),
            subtitle_track_id: Some(pgs_id.clone()),
            hdr: false,
            delivered_mode: "sdr".to_owned(),
            rendition_hash: "pgs-burn".to_owned(),
            estimated_bytes: 1_024,
            created_at: now,
            expires_at: now + 86_400,
        },
    )
    .await
    .expect("download row");

    service
        .run_job(JobContext {
            origin: JobOrigin::Queued(job_id),
            subject: Some(item.id.to_string()),
            config: serde_json::json!({}),
            now,
            progress: ProgressReporter::noop(),
            cancel: CancelToken::new(),
        })
        .await
        .expect("prepared copy with PGS burn-in");

    let row = download::find_by_id(&db.pool, download_id)
        .await
        .expect("load row");
    let output = std::path::PathBuf::from(row.file_path.expect("ready path"));
    let frame = crate::test_support::decode_frame_rgb24(&output, 1.0)
        .await
        .expect("decode output frame");
    let pixel = |x: usize, y: usize| {
        let offset = (y * 320 + x) * 3;
        [frame[offset], frame[offset + 1], frame[offset + 2]]
    };
    let burned = pixel(160, 200);
    assert!(
        burned.iter().all(|channel| *channel > 180),
        "PGS box must be burned into the prepared copy, got {burned:?}"
    );
    assert!(
        pixel(10, 10).iter().all(|channel| *channel < 60),
        "source background stays black"
    );

    // Text burn-in resolution remains intact alongside the bitmap path.
    let resolved = service
        .resolve_burn_in(item.id.clone(), srt_id)
        .await
        .expect("text burn-in resolves");
    assert_eq!(
        resolved,
        mariner_media::transcode::DownloadBurnIn::Text(srt_path)
    );
}
