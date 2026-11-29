use super::*;
use crate::services::{HlsService, RemuxService};
use std::path::Path;
use std::time::SystemTime;
use uuid::Uuid;

fn old_time() -> SystemTime {
    SystemTime::now()
        .checked_sub(Duration::from_secs(24 * 3600))
        .expect("old time")
}

fn mark_stale(path: &Path) {
    let handle = std::fs::File::open(path).expect("open dir");
    handle.set_modified(old_time()).expect("set mtime");
}

fn make_stale_dir(path: &Path) {
    std::fs::create_dir_all(path).expect("mkdir");
    mark_stale(path);
}

fn make_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("mkdir parents");
    }
    std::fs::write(path, bytes).expect("write file");
}

fn make_stale_file(path: &Path, bytes: &[u8]) {
    make_file(path, bytes);
    let handle = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open file");
    handle.set_modified(old_time()).expect("set mtime");
}

fn fresh_uuid() -> String {
    Uuid::new_v4().to_string()
}

#[tokio::test]
async fn removes_only_stale_uuid_session_dirs_and_keeps_foreign_entries() {
    let cache = tempfile::tempdir().expect("tempdir");
    let root = cache.path().join("hls");
    let stale = root.join(fresh_uuid());
    make_file(&stale.join("master.m3u8"), b"#EXTM3U\n");
    // The dir mtime is what the grace keys on; set it after its contents.
    mark_stale(&stale);
    let fresh = root.join(fresh_uuid());
    make_file(&fresh.join("master.m3u8"), b"#EXTM3U\n");
    let foreign_dir = root.join("library-root");
    make_file(&foreign_dir.join("movie.mkv"), b"media");
    let foreign_file = root.join("notes.txt");
    make_file(&foreign_file, b"operator note");

    let report = StartupReconciler::new()
        .with_hls_cache(root.clone(), Duration::from_secs(3_600))
        .run()
        .await;

    assert_eq!(report.hls.session_dirs_removed, 1);
    assert_eq!(report.hls.live_dirs_kept, 1);
    assert_eq!(report.error_count, 0, "errors: {:?}", report.errors);
    assert!(!stale.exists(), "stale session dir removed");
    assert!(fresh.exists(), "fresh session dir survives the grace");
    assert!(
        foreign_dir.join("movie.mkv").exists(),
        "foreign dir untouched"
    );
    assert!(foreign_file.exists(), "foreign file untouched");
    assert!(root.exists(), "the cache root itself is never removed");
}

#[tokio::test]
async fn reconciles_interrupted_remux_partials_tombstones_and_completed_ttl() {
    let cache = tempfile::tempdir().expect("tempdir");
    let root = cache.path().join("remux");
    let item = root.join(fresh_uuid());
    let stale_partial = item.join("1000-10-0.mp4");
    make_stale_file(&stale_partial, b"partial");
    let fresh_partial = item.join("2000-20-0.mp4");
    make_file(&fresh_partial, b"growing");
    let stale_done = item.join("3000-30-0.mp4");
    make_stale_file(&stale_done, b"done");
    make_stale_file(&RemuxService::done_marker_for(&stale_done), b"");
    let fresh_done = item.join("4000-40-0.mp4");
    make_file(&fresh_done, b"done");
    make_file(&RemuxService::done_marker_for(&fresh_done), b"");
    let stale_failed = item.join("5000-50-0.mp4");
    make_stale_file(&stale_failed, b"bad");
    make_stale_file(&RemuxService::failed_marker_for(&stale_failed), b"");
    let fresh_failed = item.join("6000-60-0.mp4");
    make_file(&fresh_failed, b"bad");
    make_file(&RemuxService::failed_marker_for(&fresh_failed), b"");
    let orphan_marker = item.join("7000-70-0.mp4.done");
    make_stale_file(&orphan_marker, b"");
    let foreign_root_file = root.join("operator.txt");
    make_file(&foreign_root_file, b"keep");
    let foreign_item = root.join("not-an-id");
    make_file(&foreign_item.join("keep.mp4"), b"keep");

    let report = StartupReconciler::new()
        .with_remux_cache(
            root.clone(),
            Duration::from_secs(3_600),
            Duration::from_secs(3_600),
            Duration::from_secs(3_600),
        )
        .run()
        .await;

    assert_eq!(report.error_count, 0, "errors: {:?}", report.errors);
    assert_eq!(report.remux.partials_removed, 1);
    assert_eq!(report.remux.completed_removed, 1);
    assert_eq!(report.remux.tombstones_removed, 1);
    assert_eq!(report.remux.orphan_markers_removed, 1);
    assert_eq!(report.remux.empty_item_dirs_removed, 0);
    assert!(!stale_partial.exists(), "interrupted partial removed");
    assert!(!stale_done.exists() && !RemuxService::done_marker_for(&stale_done).exists());
    assert!(!stale_failed.exists() && !RemuxService::failed_marker_for(&stale_failed).exists());
    assert!(!orphan_marker.exists());
    assert!(
        fresh_partial.exists(),
        "fresh partial belongs to a live job"
    );
    assert!(fresh_done.exists() && RemuxService::done_marker_for(&fresh_done).exists());
    assert!(fresh_failed.exists() && RemuxService::failed_marker_for(&fresh_failed).exists());
    assert!(foreign_root_file.exists());
    assert!(foreign_item.join("keep.mp4").exists());
    assert!(item.exists(), "item dir still holds fresh files");
}

#[tokio::test]
async fn removes_a_swept_empty_item_dir_and_app_temp_files() {
    let cache = tempfile::tempdir().expect("tempdir");
    let remux_root = cache.path().join("remux");
    let item = remux_root.join(fresh_uuid());
    let partial = item.join("1000-10-0.mp4");
    make_stale_file(&partial, b"partial");
    let downloads = cache.path().join("downloads");
    let stale_download = downloads.join(format!("{}.part.mp4", fresh_uuid()));
    make_stale_file(&stale_download, b"partial");
    let fresh_download = downloads.join(format!("{}.part.mp4", fresh_uuid()));
    make_file(&fresh_download, b"partial");
    let foreign_download = downloads.join("archive.7z");
    make_stale_file(&foreign_download, b"keep");
    let images = cache.path().join("images");
    let stale_image = images.join(fresh_uuid()).join("poster").join(format!(
        "{}.tmp{}",
        fresh_uuid(),
        std::process::id()
    ));
    make_stale_file(&stale_image, b"tmp");
    let fresh_image = images.join(fresh_uuid()).join("poster").join(format!(
        "{}.tmp{}",
        fresh_uuid(),
        std::process::id()
    ));
    make_file(&fresh_image, b"tmp");

    let report = StartupReconciler::new()
        .with_remux_cache(
            remux_root.clone(),
            Duration::from_secs(3_600),
            Duration::from_secs(3_600),
            Duration::from_secs(3_600),
        )
        .with_download_cache(downloads.clone(), Duration::from_secs(3_600))
        .with_image_cache(images.clone(), Duration::from_secs(3_600))
        .run()
        .await;

    assert_eq!(report.error_count, 0, "errors: {:?}", report.errors);
    assert_eq!(report.remux.partials_removed, 1);
    assert_eq!(report.remux.empty_item_dirs_removed, 1);
    assert!(!item.exists(), "emptied item dir removed");
    assert_eq!(report.temp.files_removed, 2);
    assert!(!stale_download.exists() && !stale_image.exists());
    assert!(fresh_download.exists() && fresh_image.exists());
    assert!(
        foreign_download.exists(),
        "foreign temp names are never touched"
    );
}

#[tokio::test]
async fn clears_ephemeral_hls_and_remux_registries() {
    let cache = tempfile::tempdir().expect("tempdir");
    let hls = HlsService::new(cache.path().join("hls"), 3_600, 8, 8);
    hls.register_test_session_for_diagnostics(crate::services::HlsTestSessionSeed {
        session_id: fresh_uuid(),
        item_id: crate::ItemId::new(),
        library_id: crate::LibraryId::new(),
        scope: crate::services::HlsSessionScope::Guest,
        completed: true,
        producer_live: false,
        paused: false,
        transcode_pid: None,
        reader_count: 0,
        segments_served: 0,
        source: None,
        start_seconds: 0.0,
    })
    .await;
    let remux = RemuxService::new(cache.path().join("remux"), 2, 3_600);

    let report = StartupReconciler::new()
        .with_hls_service(hls.clone())
        .with_remux_service(remux)
        .run()
        .await;

    assert_eq!(report.hls_sessions_cleared, 1);
    assert_eq!(report.remux_in_flight_cleared, 0);
    assert_eq!(hls.active_sessions(), 0);
}

#[tokio::test]
async fn database_gate_checks_integrity_and_checkpoints_the_wal() {
    let db = crate::test_support::test_db().await;
    let report = reconcile_database(&db.pool).await.expect("database gate");
    assert!(report.quick_check);
    assert!(report.wal_checkpoint);

    let startup = StartupReconciler::new().with_database(report).run().await;
    assert_eq!(startup.database, report);
}

/// An interrupted job queue is the queue-side twin of a partial remux:
/// the partial is what the dead handler left behind, and the queue's boot
/// recovery re-queues the row. Both are asserted here so the report is
/// proven to account for the interruption rather than hide it.
#[tokio::test]
async fn interrupted_queue_work_is_reported_and_its_partial_is_removed() {
    use crate::services::{
        ExecutorRegistry, Job, JobOutcome, QueueConfig, QueuePolicy, QueueService,
    };
    use mariner_db::models::NewJob;
    use mariner_db::models::job as job_repo;
    use std::sync::Arc;

    let db = crate::test_support::test_db().await;
    let echo: Arc<dyn crate::services::JobExecutor> = Job::new("test_echo", "Echo")
        .queue(QueuePolicy::new())
        .on(|_| async { Ok(JobOutcome::default()) })
        .executor();
    let queue = QueueService::new(db.pool.clone(), ExecutorRegistry::from_jobs(vec![echo]))
        .with_write_actor(db.handle.clone())
        .with_config(QueueConfig {
            max_concurrent: 2,
            retry_base_seconds: 0,
        });
    let now = crate::util::now_secs().unwrap_or(0);
    let _crashed = job_repo::insert(
        &db.handle,
        &NewJob {
            id: crate::JobId::new(),
            kind: "test_echo".to_owned(),
            subject: None,
            config: "{}".to_owned(),
            priority: 0,
            available_at: now,
            max_attempts: 0,
            max_interruptions: 2,
            dedupe_key: None,
            owner_user_id: None,
            created_at: now,
        },
    )
    .await
    .expect("insert");
    job_repo::claim_next(&db.pool, &db.handle, &["test_echo"], now)
        .await
        .expect("claim")
        .expect("claimed");
    let queue_report = queue.start().await.expect("queue start");

    let cache = tempfile::tempdir().expect("tempdir");
    let item = cache.path().join(fresh_uuid());
    let partial = item.join("1000-10-0.mp4");
    make_stale_file(&partial, b"partial");
    let report = StartupReconciler::new()
        .with_remux_cache(
            cache.path().to_path_buf(),
            Duration::from_secs(3_600),
            Duration::from_secs(3_600),
            Duration::from_secs(3_600),
        )
        .with_queue_recovery(queue_report)
        .run()
        .await;

    assert_eq!(report.queue.requeued, 1);
    assert_eq!(report.remux.partials_removed, 1);
    assert!(!partial.exists());
    queue.shutdown().await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn protects_a_stale_dir_held_by_a_process_it_cannot_attribute() {
    let cache = tempfile::tempdir().expect("tempdir");
    let root = cache.path().join("hls");
    let stale = root.join(fresh_uuid());
    make_stale_dir(&stale);
    let mut child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg("sleep 30")
        .arg("mariner-test")
        .arg(&stale)
        .spawn()
        .expect("spawn holder");

    let report = StartupReconciler::new()
        .with_hls_cache(root.clone(), Duration::ZERO)
        .run()
        .await;

    let _ = child.kill();
    let _ = child.wait();
    assert!(
        report.orphan_processes.unattributable_references >= 1,
        "the non-ffmpeg holder is reported"
    );
    assert!(
        stale.exists(),
        "a path held by an unattributable process is never deleted"
    );
    assert_eq!(report.hls.session_dirs_removed, 0);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn terminates_an_attributable_orphan_ffmpeg_and_removes_its_dir() {
    let cache = tempfile::tempdir().expect("tempdir");
    let root = cache.path().join("hls");
    use std::os::unix::process::CommandExt;

    let stale = root.join(fresh_uuid());
    make_stale_dir(&stale);
    // A process whose argv[0] is `ffmpeg` and whose argv references our
    // session dir is exactly the shape a crashed HLS producer leaves.
    // `/bin/sh` with an overridden argv[0] stands in for the binary: no
    // real kill -9 is faked, and the trap stops its child on SIGTERM.
    let mut child = std::process::Command::new("/bin/sh")
        .arg0("ffmpeg")
        .arg("-c")
        .arg("trap 'kill $! 2>/dev/null; exit 0' TERM; sleep 30 & wait")
        .arg(&stale)
        .spawn()
        .expect("spawn fake ffmpeg");
    let pid = child.id();
    // In production an orphan's parent is gone, so init reaps it and the
    // pid disappears. Here the test process is the parent: reap
    // concurrently so the reconciler can observe the exit instead of a
    // zombie that `kill(pid, 0)` still reports as alive.
    let (reaped_tx, reaped_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let status = child.wait();
        let _ = reaped_tx.send(status);
    });

    let report = StartupReconciler::new()
        .with_hls_cache(root.clone(), Duration::ZERO)
        .run()
        .await;

    let status = reaped_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("fake ffmpeg reaped");
    assert!(status.is_ok(), "wait observed the process");
    assert!(
        report.orphan_processes.detected >= 1,
        "pid {pid} attributed"
    );
    assert_eq!(report.orphan_processes.terminated, 1);
    assert_eq!(report.hls.session_dirs_removed, 1);
    assert!(!stale.exists(), "the orphan's session dir is reclaimed");
}

#[tokio::test]
async fn a_sweep_stops_at_its_entry_bound_and_reports_truncation() {
    let cache = tempfile::tempdir().expect("tempdir");
    let root = cache.path().join("hls");
    for _ in 0..3 {
        let dir = root.join(fresh_uuid());
        make_stale_dir(&dir);
    }

    let report = StartupReconciler::new()
        .with_hls_cache(root, Duration::ZERO)
        .with_max_entries(1)
        .run()
        .await;

    assert!(report.truncated, "the bound was hit");
    assert_eq!(report.hls.scanned, 1, "exactly one entry inspected");
    assert!(
        report.hls.session_dirs_removed <= 1,
        "no unbounded deletion"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn does_not_kill_an_ffmpeg_that_only_reads_an_app_path() {
    use std::os::unix::process::CommandExt;

    let cache = tempfile::tempdir().expect("tempdir");
    let root = cache.path().join("hls");
    let stale = root.join(fresh_uuid());
    make_stale_dir(&stale);
    // argv[0] is `ffmpeg`, but the app path is an INPUT and the output (last
    // argument) is elsewhere — not our orphan producer, so it is protected.
    let mut child = std::process::Command::new("/bin/sh")
        .arg0("ffmpeg")
        .arg("-c")
        .arg("trap 'kill $! 2>/dev/null; exit 0' TERM; sleep 30 & wait")
        .arg(&stale)
        .arg(cache.path().join("elsewhere.mp4"))
        .spawn()
        .expect("spawn fake reader");

    let report = StartupReconciler::new()
        .with_hls_cache(root, Duration::ZERO)
        .run()
        .await;

    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(report.orphan_processes.terminated, 0);
    assert!(report.orphan_processes.unattributable_references >= 1);
    assert!(stale.exists(), "a reader's path is never reclaimed");
}
