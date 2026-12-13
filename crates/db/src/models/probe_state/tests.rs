//! Probe-verdict repository tests.

use super::*;
use crate::LibraryId;
use crate::models::library::LibraryType;
use crate::models::media_item::{self, NewMediaItem};
use crate::models::technical_info;
use crate::test_support::{now_secs, seed_library, test_db};
use mariner_types::{PROBE_VERSION, ProbedTechnicalInfo};

async fn seed_item(
    db: &crate::test_support::TestDb,
    name: &str,
) -> (LibraryId, crate::models::MediaItem) {
    let lib = seed_library(&db.handle, name, LibraryType::Movie, "").await;
    let t = now_secs();
    let item = media_item::insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/movies/probe_state.mkv".to_owned())
            .size(1_024)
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
    .expect("seed item");
    (lib.id, item)
}

#[tokio::test]
async fn a_successful_probe_writes_an_ok_verdict() {
    let db = test_db().await;
    let (_, item) = seed_item(&db, "Movies").await;

    technical_info::store_probe_result(
        &db.pool,
        &db.handle,
        item.id.clone(),
        &ProbedTechnicalInfo::default(),
    )
    .await
    .expect("store probe result");

    let state = find_by_media_item_id(&db.pool, item.id)
        .await
        .expect("query")
        .expect("ok verdict row");
    assert_eq!(state.state, ProbeState::Ok);
    assert_eq!(state.attempt_count, 0);
    assert!(state.last_error.is_none());
    assert_eq!(state.source_mtime, item.mtime);
    assert_eq!(state.source_size, item.size);
    assert_eq!(state.probe_version, PROBE_VERSION);
}

#[tokio::test]
async fn failures_increment_only_for_the_same_source_version() {
    let db = test_db().await;
    let (_, item) = seed_item(&db, "Movies").await;

    let first = record_probe_failure(
        &db.pool,
        &db.handle,
        item.id.clone(),
        item.mtime,
        item.size,
        PROBE_VERSION,
        "ffprobe failed (exit status: 1)",
    )
    .await
    .expect("first failure");
    assert_eq!(first.state, ProbeState::Failed);
    assert_eq!(first.attempt_count, 1);

    let second = record_probe_failure(
        &db.pool,
        &db.handle,
        item.id.clone(),
        item.mtime,
        item.size,
        PROBE_VERSION,
        "ffprobe failed again",
    )
    .await
    .expect("second failure");
    assert_eq!(second.attempt_count, 2);
    assert_eq!(
        second.last_error.as_deref(),
        Some("ffprobe failed again"),
        "the latest error is the one surfaced"
    );

    let changed = record_probe_failure(
        &db.pool,
        &db.handle,
        item.id.clone(),
        item.mtime + 1,
        item.size,
        PROBE_VERSION,
        "a replaced file starts a fresh budget",
    )
    .await
    .expect("changed-file failure");
    assert_eq!(changed.attempt_count, 1);
    assert_eq!(changed.source_mtime, item.mtime + 1);
}

#[tokio::test]
async fn a_success_resets_the_failure_budget() {
    let db = test_db().await;
    let (_, item) = seed_item(&db, "Movies").await;
    for _ in 0..2 {
        record_probe_failure(
            &db.pool,
            &db.handle,
            item.id.clone(),
            item.mtime,
            item.size,
            PROBE_VERSION,
            "boom",
        )
        .await
        .expect("failure");
    }

    technical_info::store_probe_result(
        &db.pool,
        &db.handle,
        item.id.clone(),
        &ProbedTechnicalInfo::default(),
    )
    .await
    .expect("store probe result");

    let state = find_by_media_item_id(&db.pool, item.id)
        .await
        .expect("query")
        .expect("ok verdict row");
    assert_eq!(state.state, ProbeState::Ok);
    assert_eq!(state.attempt_count, 0);
    assert!(state.last_error.is_none());
}

#[tokio::test]
async fn batch_read_returns_every_verdict() {
    let db = test_db().await;
    let (_, ok_item) = seed_item(&db, "Movies OK").await;
    let (_, failed_item) = seed_item(&db, "Movies Failed").await;
    technical_info::store_probe_result(
        &db.pool,
        &db.handle,
        ok_item.id.clone(),
        &ProbedTechnicalInfo::default(),
    )
    .await
    .expect("store probe result");
    record_probe_failure(
        &db.pool,
        &db.handle,
        failed_item.id.clone(),
        failed_item.mtime,
        failed_item.size,
        PROBE_VERSION,
        "boom",
    )
    .await
    .expect("failure");

    let states = find_for_items_batch(&db.pool, &[ok_item.id, failed_item.id])
        .await
        .expect("batch query");
    assert_eq!(states.len(), 2);
    assert!(states.values().any(|s| s.state == ProbeState::Ok));
    assert!(states.values().any(|s| s.state == ProbeState::Failed));
}

#[tokio::test]
async fn deleting_the_item_removes_the_verdict() {
    let db = test_db().await;
    let (_, item) = seed_item(&db, "Movies").await;
    record_probe_failure(
        &db.pool,
        &db.handle,
        item.id.clone(),
        item.mtime,
        item.size,
        PROBE_VERSION,
        "boom",
    )
    .await
    .expect("failure");

    media_item::delete(&db.handle, item.id.clone())
        .await
        .expect("delete item");

    assert!(
        find_by_media_item_id(&db.pool, item.id)
            .await
            .expect("query")
            .is_none(),
        "the verdict row must cascade with its item"
    );
}
