//! Marker-analysis repository tests — status row lifecycle.

use super::model::{AnalysisStatus, AttemptCountOp, MarkerAnalysis};
use crate::models::library::LibraryType;
use crate::models::marker_analysis::{
    find_by_season, find_failed_by_library_id, mark_failed, mark_pending,
};
use crate::models::media_item::{self, NewMediaItem};
use crate::models::{tv_season, tv_show};
use crate::test_support::{now_secs, seed_library, test_db};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{ItemId, LibraryId, SeasonId, ShowId};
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

/// Seed one show with the given seasons in an existing library.
async fn seed_show_in_library(
    handle: &WriteActorHandle,
    pool: &SqlitePool,
    library_id: LibraryId,
    title: &str,
    season_numbers: &[i64],
) -> (ShowId, Vec<SeasonId>) {
    let entries = season_numbers
        .iter()
        .map(|&season_number| (title.to_owned(), season_number, title.to_owned()))
        .collect();
    handle
        .scaffold_tv_hierarchy(library_id.clone(), entries)
        .await
        .expect("scaffold show + seasons");
    let show = tv_show::find_by_library_id(pool, library_id)
        .await
        .expect("find shows")
        .into_iter()
        .find(|show| show.title == title)
        .expect("seeded show");
    let mut seasons = tv_season::find_by_show_id(pool, show.id.clone())
        .await
        .expect("find seasons");
    seasons.sort_by_key(|season| season.season_number);
    (
        show.id,
        seasons.into_iter().map(|season| season.id).collect(),
    )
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

    // …and an admin force reset bypasses the evidence ceiling.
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

#[tokio::test]
async fn failed_rows_expose_show_title_and_scope_by_library_and_status() {
    // Regression for the markers-status 500: the query selected the nonexistent
    // `tv_shows.name` column instead of `tv_shows.title`.
    let db = test_db().await;
    let tv = seed_library(&db.handle, "TV A", LibraryType::Tv, "/tv-a").await;
    let other_tv = seed_library(&db.handle, "TV B", LibraryType::Tv, "/tv-b").await;
    let movies = seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;

    let (show_id, seasons) = seed_show_in_library(
        &db.handle,
        &db.pool,
        tv.id.clone(),
        "Alpha Show",
        &[1, 2, 3],
    )
    .await;
    let (other_show_id, other_seasons) = seed_show_in_library(
        &db.handle,
        &db.pool,
        other_tv.id.clone(),
        "Other Show",
        &[1],
    )
    .await;

    // Season 1 failed: included, with the show title as show_title.
    mark_failed(
        &db.handle,
        &show_id,
        seasons[0].clone(),
        "h1".into(),
        1,
        4,
        "extract failed".into(),
    )
    .await
    .expect("fail season 1");
    // Season 2 pending: excluded.
    mark_pending(
        &db.handle,
        &show_id,
        seasons[1].clone(),
        4,
        "h2".into(),
        1,
        AttemptCountOp::Reset,
    )
    .await
    .expect("pending season 2");
    // Season 3 completed: excluded.
    mark_failed(
        &db.handle,
        &show_id,
        seasons[2].clone(),
        "h3".into(),
        1,
        4,
        "transient".into(),
    )
    .await
    .expect("fail season 3");
    db.handle
        .update(
            WritePriority::Low,
            TableName::MarkerAnalysis,
            vec!["status"],
            vec![SqlValue::text("completed")],
            vec!["season_id"],
            vec![SqlValue::text(seasons[2].to_string())],
        )
        .await
        .expect("mark season 3 completed");
    // Failure in another TV library: isolated from this library's rows.
    mark_failed(
        &db.handle,
        &other_show_id,
        other_seasons[0].clone(),
        "hb".into(),
        1,
        2,
        "other failed".into(),
    )
    .await
    .expect("fail other show");

    let rows = find_failed_by_library_id(
        &db.pool,
        tv.id.clone(),
        mariner_types::PageWindow::default(),
    )
    .await
    .expect("failed rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].show_id, show_id);
    assert_eq!(rows[0].season_id, seasons[0]);
    assert_eq!(rows[0].show_title, "Alpha Show");
    assert_eq!(rows[0].season_number, Some(1));
    assert_eq!(rows[0].episode_count, 4);
    assert_eq!(rows[0].attempt_count, 1);
    assert_eq!(rows[0].last_error.as_deref(), Some("extract failed"));
    assert!(rows[0].analyzed_at.is_some());

    let other_rows =
        find_failed_by_library_id(&db.pool, other_tv.id, mariner_types::PageWindow::default())
            .await
            .expect("other library rows");
    assert_eq!(other_rows.len(), 1);
    assert_eq!(other_rows[0].show_title, "Other Show");

    let movie_rows =
        find_failed_by_library_id(&db.pool, movies.id, mariner_types::PageWindow::default())
            .await
            .expect("movie library rows");
    assert!(movie_rows.is_empty());
}

#[tokio::test]
async fn failed_rows_are_ordered_newest_first() {
    let db = test_db().await;
    let tv = seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
    let (show_id, seasons) =
        seed_show_in_library(&db.handle, &db.pool, tv.id.clone(), "Ordered Show", &[1, 2]).await;

    for (season_id, hash, last_error) in [
        (&seasons[0], "h1", "first failed"),
        (&seasons[1], "h2", "second failed"),
    ] {
        mark_failed(
            &db.handle,
            &show_id,
            season_id.clone(),
            hash.into(),
            1,
            2,
            last_error.into(),
        )
        .await
        .expect("mark failed");
    }
    for (season_id, updated_at) in [(&seasons[0], 100_i64), (&seasons[1], 200_i64)] {
        db.handle
            .update(
                WritePriority::Low,
                TableName::MarkerAnalysis,
                vec!["updated_at"],
                vec![SqlValue::integer(updated_at)],
                vec!["season_id"],
                vec![SqlValue::text(season_id.to_string())],
            )
            .await
            .expect("set updated_at");
    }

    let rows = find_failed_by_library_id(&db.pool, tv.id, mariner_types::PageWindow::default())
        .await
        .expect("failed rows");
    let season_ids: Vec<SeasonId> = rows.into_iter().map(|row| row.season_id).collect();
    assert_eq!(season_ids, vec![seasons[1].clone(), seasons[0].clone()]);
}
