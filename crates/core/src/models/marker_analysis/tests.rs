//! Marker-analysis repository tests — status row lifecycle (D-7).

use super::model::{AnalysisStatus, AttemptCountOp, MarkerAnalysis};
use crate::domain::{ItemId, SeasonId, ShowId};
use crate::models::library::LibraryType;
use crate::models::marker_analysis::{find_by_season, mark_failed, mark_pending};
use crate::models::media_item::{self, NewMediaItem};
use crate::models::{tv_season, tv_show};
use crate::test_support::{now_secs, seed_library, test_db};
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

async fn seed_show_and_season(handle: &WriteActorHandle, pool: &SqlitePool) -> (ShowId, SeasonId) {
    let lib = seed_library(handle, "TV", LibraryType::Tv, "").await;
    handle
        .scaffold_tv_hierarchy(
            lib.id.clone(),
            vec![("Test Show".to_string(), 1, "Test Show".to_string())],
        )
        .await
        .expect("scaffold show + season");
    let show = tv_show::find_by_library_id(pool, lib.id.clone())
        .await
        .expect("find shows")
        .into_iter()
        .next()
        .expect("one show");
    let season = tv_season::find_by_show_id(pool, show.id.clone())
        .await
        .expect("find seasons")
        .into_iter()
        .next()
        .expect("one season");
    (show.id, season.id)
}

async fn seed_episode(handle: &WriteActorHandle, season_id: &SeasonId) -> ItemId {
    let t = now_secs();
    let lib = seed_library(handle, "TV 2", LibraryType::Tv, "").await;
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/tv/show.mkv".to_owned())
            .size(1_000)
            .mtime(t)
            .season_id(Some(season_id.clone()))
            .episode_number(Some(1))
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("seed episode")
    .id
}

/// The stored row's attempt_count.
async fn attempts(db: &crate::test_support::TestDb, season_id: &SeasonId) -> i64 {
    find_by_season(&db.pool, season_id.clone())
        .await
        .expect("find")
        .expect("row exists")
        .attempt_count
}

#[tokio::test]
async fn pending_then_failed_round_trips_attempt_count() {
    let db = test_db().await;
    let (show_id, season_id) = seed_show_and_season(&db.handle, &db.pool).await;
    let _ep = seed_episode(&db.handle, &season_id).await;

    mark_pending(
        &db.handle,
        &show_id,
        season_id.clone(),
        1,
        "abc".into(),
        1,
        AttemptCountOp::Reset,
    )
    .await
    .expect("mark pending");

    let row: MarkerAnalysis = find_by_season(&db.pool, season_id.clone())
        .await
        .expect("find")
        .expect("row exists");
    assert_eq!(row.status, AnalysisStatus::Pending);
    assert_eq!(row.episode_count, 1);
    assert_eq!(row.episode_set_hash, "abc");
    assert_eq!(row.attempt_count, 0);
    assert!(row.analyzed_at.is_none());

    mark_failed(
        &db.handle,
        &show_id,
        season_id.clone(),
        "abc".into(),
        1,
        1,
        "boom".into(),
    )
    .await
    .expect("mark failed");

    let row = find_by_season(&db.pool, season_id.clone())
        .await
        .expect("find")
        .expect("row exists");
    assert_eq!(row.status, AnalysisStatus::Failed);
    assert_eq!(row.last_error.as_deref(), Some("boom"));
    assert_eq!(row.attempt_count, 1);
    assert!(row.analyzed_at.is_some());
}

#[tokio::test]
async fn retry_enqueue_preserves_attempt_count_until_force_resets() {
    // H1 regression: a re-enqueue with UNCHANGED evidence (a due retry of a
    // failed row, or crash recovery of a pending one) must preserve the
    // stored attempt_count — the old `mark_pending` wrote 0 verbatim, so the
    // count oscillated 1→0→1 and the retry ceiling never engaged.
    let db = test_db().await;
    let (show_id, season_id) = seed_show_and_season(&db.handle, &db.pool).await;
    let _ep = seed_episode(&db.handle, &season_id).await;

    // Attempt 1: enqueued fresh, fails.
    mark_pending(
        &db.handle,
        &show_id,
        season_id.clone(),
        1,
        "abc".into(),
        1,
        AttemptCountOp::Reset,
    )
    .await
    .expect("pending");
    mark_failed(
        &db.handle,
        &show_id,
        season_id.clone(),
        "abc".into(),
        1,
        1,
        "boom 1".into(),
    )
    .await
    .expect("fail 1");
    assert_eq!(attempts(&db, &season_id).await, 1);

    // Retry with unchanged evidence: preserve, then fail again → 2.
    mark_pending(
        &db.handle,
        &show_id,
        season_id.clone(),
        1,
        "abc".into(),
        1,
        AttemptCountOp::Preserve,
    )
    .await
    .expect("retry pending");
    assert_eq!(
        attempts(&db, &season_id).await,
        1,
        "preserve must not reset"
    );
    mark_failed(
        &db.handle,
        &show_id,
        season_id.clone(),
        "abc".into(),
        1,
        1,
        "boom 2".into(),
    )
    .await
    .expect("fail 2");
    assert_eq!(attempts(&db, &season_id).await, 2);

    // Third retry + failure → 3 (the ceiling for max_analysis_attempts=5
    // used by the service is 5; the repo itself is ceiling-agnostic — the
    // point is the count keeps climbing instead of stalling at 1).
    mark_pending(
        &db.handle,
        &show_id,
        season_id.clone(),
        1,
        "abc".into(),
        1,
        AttemptCountOp::Preserve,
    )
    .await
    .expect("retry pending 2");
    assert_eq!(attempts(&db, &season_id).await, 2);
    mark_failed(
        &db.handle,
        &show_id,
        season_id.clone(),
        "abc".into(),
        1,
        1,
        "boom 3".into(),
    )
    .await
    .expect("fail 3");
    assert_eq!(attempts(&db, &season_id).await, 3);

    // New evidence resets (a changed episode set starts a fresh gate)…
    mark_pending(
        &db.handle,
        &show_id,
        season_id.clone(),
        1,
        "new-hash".into(),
        1,
        AttemptCountOp::Reset,
    )
    .await
    .expect("pending new evidence");
    assert_eq!(attempts(&db, &season_id).await, 0);

    // …and an admin force resets even with unchanged evidence (ceiling
    // bypass, D-7).
    mark_pending(
        &db.handle,
        &show_id,
        season_id.clone(),
        1,
        "abc".into(),
        1,
        AttemptCountOp::Reset,
    )
    .await
    .expect("force reset");
    assert_eq!(attempts(&db, &season_id).await, 0);
}
