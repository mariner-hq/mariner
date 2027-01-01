use crate::{ItemId, UserId};
use sqlx::SqlitePool;
use uuid::Uuid;

use super::*;
use crate::test_support;

struct TestContext {
    #[allow(dead_code)]
    _db: test_support::TestDb,
    pool: SqlitePool,
    handle: crate::write_actor::WriteActorHandle,
    user_id: UserId,
    t: i64,
}

async fn setup() -> TestContext {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();
    let user = test_support::seed_user(&db.handle, "testuser", false).await;

    TestContext {
        pool: db.pool.clone(),
        handle: db.handle.clone(),
        user_id: user.id,
        t,
        _db: db,
    }
}

#[tokio::test]
async fn invalid_progress_floors_never_reach_sql() {
    assert!(ProgressFloor::from_percent(101).is_err());
    for boundary in [0, 7, 14, 100] {
        assert!(ProgressFloor::from_percent(boundary).is_ok());
    }
    let ctx = setup().await;
    for fraction in [f64::NAN, f64::INFINITY, -0.01, 1.01] {
        assert!(
            find_continue_watching(&ctx.pool, ctx.user_id.clone(), fraction, None)
                .await
                .is_err()
        );
        assert!(
            find_up_next(&ctx.pool, ctx.user_id.clone(), fraction, None)
                .await
                .is_err()
        );
    }
}

async fn insert_test_media_item(
    handle: &crate::write_actor::WriteActorHandle,
    t: i64,
    suffix: &str,
) -> ItemId {
    let lib = test_support::seed_library(
        handle,
        &format!("TestLib_{suffix}"),
        crate::models::LibraryType::Movie,
        "",
    )
    .await;

    let item = crate::models::media_item::insert(
        handle,
        &crate::models::NewMediaItem::builder()
            .library_id(lib.id)
            .path(format!("/test/movie_{suffix}.mkv"))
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
    .expect("insert test media item");

    item.id
}

/// Upsert with an explicit timestamp, so ordering tests are deterministic.
#[allow(clippy::too_many_arguments)]
async fn upsert_at(
    pool: &SqlitePool,
    handle: &crate::write_actor::WriteActorHandle,
    user_id: UserId,
    media_item_id: ItemId,
    position: f64,
    duration: f64,
    completed: bool,
    updated_at: i64,
) -> PlaybackState {
    upsert(
        pool,
        handle,
        &UpsertPlaybackState {
            user_id,
            media_item_id,
            position_seconds: position,
            duration_seconds: duration,
            completion: CompletionUpdate::Set(completed),
            updated_at,
        },
    )
    .await
    .expect("upsert playback state")
}

#[tokio::test]
async fn upsert_inserts_new_row() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "insert").await;

    let row = upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        120.5,
        3600.0,
        false,
        ctx.t,
    )
    .await;

    assert!(
        Uuid::parse_str(row.id.as_str()).is_ok(),
        "row should get a generated id"
    );
    assert_eq!(row.user_id, ctx.user_id);
    assert_eq!(row.media_item_id, item_id);
    assert_eq!(row.position_seconds, 120.5);
    assert_eq!(row.duration_seconds, 3600.0);
    assert!(!row.completed);
    assert_eq!(row.created_at, ctx.t);
    assert_eq!(row.updated_at, ctx.t);
}

#[tokio::test]
async fn upsert_updates_existing_row_and_preserves_created_at() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "update").await;

    let first = upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        100.0,
        3600.0,
        false,
        ctx.t,
    )
    .await;
    let later = upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        200.0,
        3600.0,
        false,
        ctx.t + 100,
    )
    .await;

    // Same row id — the upsert replaced, not appended.
    assert_eq!(later.id, first.id);
    assert_eq!(later.position_seconds, 200.0);
    assert_eq!(later.updated_at, ctx.t + 100);
    assert_eq!(
        later.created_at, first.created_at,
        "created_at must be preserved across updates (original first-seen)"
    );

    let all = find_continue_watching(&ctx.pool, ctx.user_id, 0.05, None)
        .await
        .expect("find_continue_watching");
    assert_eq!(all.len(), 1);
}

#[tokio::test]
async fn upsert_counts_each_completed_viewing_once() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "plays").await;

    // A fresh completed insert is one play.
    let first = upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        980.0,
        1000.0,
        true,
        ctx.t,
    )
    .await;
    assert_eq!(first.play_count, 1);

    // A duplicate end-of-item report while still completed is not a new play.
    let duplicate = upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        990.0,
        1000.0,
        true,
        ctx.t + 10,
    )
    .await;
    assert_eq!(duplicate.play_count, 1);

    // Rewatch: reset to in-progress, then complete again → two plays.
    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        50.0,
        1000.0,
        false,
        ctx.t + 20,
    )
    .await;
    let rewatch = upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id,
        980.0,
        1000.0,
        true,
        ctx.t + 30,
    )
    .await;
    assert_eq!(rewatch.play_count, 2);
}

#[tokio::test]
async fn upsert_does_not_count_in_progress_updates() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "in-progress").await;

    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        100.0,
        1000.0,
        false,
        ctx.t,
    )
    .await;
    let row = upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id,
        200.0,
        1000.0,
        false,
        ctx.t + 10,
    )
    .await;
    assert!(!row.completed);
    assert_eq!(
        row.play_count, 0,
        "in-progress updates never count as a play"
    );
}

#[tokio::test]
async fn find_by_user_and_item_returns_none_when_absent() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "absent").await;

    let found = find_by_user_and_item(&ctx.pool, ctx.user_id, item_id)
        .await
        .expect("find_by_user_and_item");
    assert!(found.is_none());
}

#[tokio::test]
async fn find_by_user_and_item_returns_saved_row() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "saved").await;

    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        42.0,
        3600.0,
        false,
        ctx.t,
    )
    .await;

    let found = find_by_user_and_item(&ctx.pool, ctx.user_id, item_id.clone())
        .await
        .expect("find_by_user_and_item")
        .expect("row exists");
    assert_eq!(found.position_seconds, 42.0);

    let other_user = test_support::seed_user(&ctx._db.handle, "otheruser", false).await;
    let other_user_id = other_user.id;
    let not_found = find_by_user_and_item(&ctx.pool, other_user_id, item_id)
        .await
        .expect("find_by_user_and_item");
    assert!(not_found.is_none());
}

#[tokio::test]
async fn continue_watching_excludes_below_ignore_floor() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "floor").await;

    // 4% of 1000s = 40s — below the 5% floor.
    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        40.0,
        1000.0,
        false,
        ctx.t,
    )
    .await;

    let rows = find_continue_watching(&ctx.pool, ctx.user_id, 0.05, None)
        .await
        .expect("find_continue_watching");
    assert!(rows.is_empty(), "below-floor row must not appear");
}

#[tokio::test]
async fn continue_watching_includes_row_at_ignore_floor() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "floor_edge").await;

    // Exactly 5% of 1000s = 50s — at/above the floor IS included.
    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        50.0,
        1000.0,
        false,
        ctx.t,
    )
    .await;

    let rows = find_continue_watching(&ctx.pool, ctx.user_id, 0.05, None)
        .await
        .expect("find_continue_watching");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].media_item_id, item_id);
}

#[tokio::test]
async fn continue_watching_excludes_completed_rows() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "completed").await;

    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        1000.0,
        1000.0,
        true,
        ctx.t,
    )
    .await;

    let rows = find_continue_watching(&ctx.pool, ctx.user_id, 0.05, None)
        .await
        .expect("find_continue_watching");
    assert!(
        rows.is_empty(),
        "completed rows must drop out of continue-watching"
    );
}

#[tokio::test]
async fn continue_watching_orders_most_recently_updated_first() {
    let ctx = setup().await;
    let item_a = insert_test_media_item(&ctx.handle, ctx.t, "order_a").await;
    let item_b = insert_test_media_item(&ctx.handle, ctx.t, "order_b").await;

    // A updated at t, B at t+100 — explicit timestamps keep the ordering
    // assertion deterministic.
    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_a.clone(),
        100.0,
        1000.0,
        false,
        ctx.t,
    )
    .await;
    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_b.clone(),
        100.0,
        1000.0,
        false,
        ctx.t + 100,
    )
    .await;

    let rows = find_continue_watching(&ctx.pool, ctx.user_id, 0.05, None)
        .await
        .expect("find_continue_watching");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].media_item_id, item_b, "most recently updated first");
    assert_eq!(rows[1].media_item_id, item_a);
}

#[tokio::test]
async fn invalid_counter_updates_leave_credits_fence_and_receipt_unchanged() {
    use crate::write_actor::{SqlValue, TableName, WritePriority};
    let ctx = setup().await;
    let item = insert_test_media_item(&ctx.handle, ctx.t, "count_guard").await;
    let save = PlaybackMutation {
        expected_revision: 0,
        receipt: Some("retry-completion".into()),
        change: PlaybackChange::Save {
            params: UpsertPlaybackState {
                user_id: ctx.user_id.clone(),
                media_item_id: item.clone(),
                position_seconds: 99.0,
                duration_seconds: 100.0,
                completion: CompletionUpdate::Set(true),
                updated_at: ctx.t,
            },
            replay: false,
        },
    };
    assert!(compare_and_set(&ctx.handle, save).await.unwrap());
    let before = snapshot(&ctx.pool, &ctx.user_id, &item).await.unwrap();
    let credits = stats_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .unwrap();
    assert_eq!(before.receipt.as_deref(), Some("retry-completion"));
    assert_eq!(before.revision, 1);
    assert_eq!(
        (credits.total_plays, credits.total_watched_seconds),
        (1, 100)
    );

    // Bypass the normal completion calculation. A fractional increase
    // exercises the storage-class check independently of the decrease check.
    for invalid in [SqlValue::integer(0), SqlValue::real(1.5)] {
        let err = ctx
            .handle
            .update(
                WritePriority::High,
                TableName::PlaybackState,
                vec!["play_count"],
                vec![invalid],
                vec!["user_id", "media_item_id"],
                vec![
                    SqlValue::text(ctx.user_id.to_string()),
                    SqlValue::text(item.to_string()),
                ],
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("invalid lifetime play count"),
            "{err}"
        );
        let after = snapshot(&ctx.pool, &ctx.user_id, &item).await.unwrap();
        assert_eq!(after.state, before.state);
        assert_eq!(after.revision, before.revision);
        assert_eq!(after.receipt, before.receipt);
        assert_eq!(
            stats_for_user(&ctx.pool, ctx.user_id.clone())
                .await
                .unwrap(),
            credits
        );
    }
}

#[tokio::test]
async fn admin_started_titles_count_rewatches_once_and_exclude_empty_resets() {
    let ctx = setup().await;
    let first = insert_test_media_item(&ctx.handle, ctx.t, "rewatch").await;
    let second = insert_test_media_item(&ctx.handle, ctx.t, "new").await;
    let save = async |item: &ItemId, completed| {
        upsert_at(
            &ctx.pool,
            &ctx.handle,
            ctx.user_id.clone(),
            item.clone(),
            if completed { 99.0 } else { 50.0 },
            100.0,
            completed,
            ctx.t,
        )
        .await
    };
    let check = async |started, in_progress| {
        let stats = admin_stats_for_user(&ctx.pool, ctx.user_id.clone())
            .await
            .unwrap();
        assert_eq!(stats.totals.total_completed_items, 1);
        assert_eq!(stats.totals.total_plays, 1);
        assert_eq!(stats.in_progress_items, in_progress);
        assert_eq!(stats.total_started_items, started);
    };
    save(&first, true).await;
    save(&first, false).await;
    check(1, 1).await;
    let reset = async |item, expected_revision| {
        assert!(
            compare_and_set(
                &ctx.handle,
                PlaybackMutation {
                    expected_revision,
                    receipt: None,
                    change: PlaybackChange::Reset(ctx.user_id.clone(), item),
                }
            )
            .await
            .unwrap()
        );
    };
    reset(first, 2).await;
    save(&second, false).await;
    check(2, 1).await;
    reset(second, 1).await;
    check(1, 0).await;
}

#[tokio::test]
async fn reset_clears_only_progress_and_keeps_lifetime_statistics_and_fence() {
    let ctx = setup().await;
    let item = insert_test_media_item(&ctx.handle, ctx.t, "stats_reset").await;
    test_support::seed_media_metadata(&ctx.handle, &item, "History").await;
    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item.clone(),
        98.0,
        100.0,
        true,
        ctx.t,
    )
    .await;
    let before = stats_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .unwrap();
    assert_eq!((before.total_plays, before.total_watched_seconds), (1, 100));
    assert!(
        compare_and_set(
            &ctx.handle,
            PlaybackMutation {
                expected_revision: 1,
                receipt: Some("reset".into()),
                change: PlaybackChange::Reset(ctx.user_id.clone(), item.clone()),
            }
        )
        .await
        .unwrap()
    );
    let after = stats_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .unwrap();
    assert_eq!(
        (
            after.total_plays,
            after.total_watched_seconds,
            after.total_completed_items
        ),
        (1, 100, 1)
    );
    assert_eq!(before, after);
    let admin = admin_stats_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .unwrap();
    assert_eq!(admin.in_progress_items, 0);
    assert_eq!(admin.library_breakdown[0].plays, 1);
    assert_eq!(admin.library_breakdown[0].watched_seconds, 100);
    assert_eq!(admin.top_titles[0].plays, 1);
    assert_eq!(admin.top_titles[0].watched_seconds, 100);
    assert!(
        find_continue_watching(&ctx.pool, ctx.user_id.clone(), 0.0, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        find_by_user_and_item(&ctx.pool, ctx.user_id.clone(), item.clone())
            .await
            .unwrap()
            .is_none()
    );
    let batch = visible_snapshots(
        &ctx.pool,
        &ctx.user_id,
        std::slice::from_ref(&item),
        true,
        None,
    )
    .await
    .unwrap();
    assert!(batch[&item].state.is_none());
    assert_eq!(batch[&item].revision, 2);
    let fence = snapshot(&ctx.pool, &ctx.user_id, &item).await.unwrap();
    assert_eq!(fence.revision, 2);
    assert!(fence.state.is_none());
    assert_eq!(fence.receipt.as_deref(), Some("reset"));
    let restarted = upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item.clone(),
        120.0,
        240.0,
        false,
        ctx.t + 10,
    )
    .await;
    assert_eq!(restarted.play_count, 1);
    assert_eq!(
        stats_for_user(&ctx.pool, ctx.user_id.clone())
            .await
            .unwrap(),
        before
    );
    crate::models::media_metadata::delete(&ctx.handle, item.clone())
        .await
        .unwrap();
    crate::models::media_item::delete(&ctx.handle, item.clone())
        .await
        .unwrap();
    assert_eq!(
        snapshot(&ctx.pool, &ctx.user_id, &item)
            .await
            .unwrap()
            .revision,
        0
    );
    assert_eq!(
        stats_for_user(&ctx.pool, ctx.user_id)
            .await
            .unwrap()
            .total_plays,
        0
    );
}

#[tokio::test]
async fn watched_browse_filters_use_current_completion_for_movies_and_shows() {
    use crate::models::browse_query::{
        BrowseParams, BrowseQuery, BrowseScope, FilterField, FilterNode, FilterOperator,
        FilterValue, browse_matches, count_browse_matches,
    };
    let ctx = setup().await;
    let movie = insert_test_media_item(&ctx.handle, ctx.t, "watched_filter").await;
    let tv = test_support::seed_library(&ctx.handle, "TV", crate::LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(&ctx.handle, &tv.id, "Show", None).await;
    let season = test_support::seed_tv_season(&ctx.handle, &show.id, 1).await;
    let episode = test_support::seed_media_item_with(
        &ctx.handle,
        &tv.id,
        "/tv/show/s01e01.mkv",
        test_support::SeedMediaItemOptions {
            season_id: Some(season.id),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    let mut query = BrowseQuery::new(BrowseScope::All, 0, 20);
    query.filter = Some(FilterNode::clause(
        FilterField::Watched,
        FilterOperator::Eq,
        FilterValue::Bool(true),
    ));
    let params = BrowseParams::new(&query, None, None, Some(&ctx.user_id), ctx.t);
    for item in [movie, episode.id] {
        test_support::seed_media_metadata(&ctx.handle, &item, "Title").await;
        upsert_at(
            &ctx.pool,
            &ctx.handle,
            ctx.user_id.clone(),
            item.clone(),
            99.0,
            100.0,
            true,
            ctx.t,
        )
        .await;
        assert_eq!(count_browse_matches(&ctx.pool, &params).await.unwrap(), 1);
        assert!(
            compare_and_set(
                &ctx.handle,
                PlaybackMutation {
                    expected_revision: 1,
                    receipt: None,
                    change: PlaybackChange::Reset(ctx.user_id.clone(), item),
                }
            )
            .await
            .unwrap()
        );
        assert!(browse_matches(&ctx.pool, &params).await.unwrap().is_empty());
    }
    assert_eq!(
        stats_for_user(&ctx.pool, ctx.user_id)
            .await
            .unwrap()
            .total_plays,
        2
    );
}

#[tokio::test]
async fn only_new_completions_credit_their_own_duration_and_month() {
    let ctx = setup().await;
    let item = insert_test_media_item(&ctx.handle, ctx.t, "monthly_plays").await;
    test_support::seed_media_metadata(&ctx.handle, &item, "Rewatch").await;
    let save = async |duration, completed, at| {
        upsert_at(
            &ctx.pool,
            &ctx.handle,
            ctx.user_id.clone(),
            item.clone(),
            if completed { duration } else { 10.0 },
            duration,
            completed,
            at,
        )
        .await
    };
    save(100.0, true, 1000).await;
    save(300.0, true, ctx.t).await;
    save(300.0, false, ctx.t).await;
    let before = stats_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .unwrap();
    assert_eq!((before.total_plays, before.total_watched_seconds), (1, 100));
    assert!(before.monthly.iter().all(|m| m.watched_seconds == 0));
    save(250.0, true, ctx.t).await;
    save(450.0, true, ctx.t).await;
    let after = admin_stats_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .unwrap();
    assert_eq!(
        (after.totals.total_plays, after.totals.total_watched_seconds),
        (2, 350)
    );
    assert_eq!(after.totals.total_completed_items, 1);
    assert_eq!(
        after
            .totals
            .monthly
            .iter()
            .map(|m| m.watched_seconds)
            .sum::<i64>(),
        250
    );
    assert_eq!(after.top_titles[0].watched_seconds, 350);
    assert_eq!(after.library_breakdown[0].plays, 2);
    assert_eq!(after.library_breakdown[0].completed_items, 1);
}

#[tokio::test]
async fn deleting_media_item_cascades_playback_state_rows() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "item_cascade").await;

    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        500.0,
        1000.0,
        false,
        ctx.t,
    )
    .await;

    // Deleting the media item must remove the playback row without erroring
    // (ON DELETE CASCADE — deliberately unlike collections' RESTRICT).
    crate::models::media_item::delete(&ctx.handle, item_id.clone())
        .await
        .expect("delete media item");

    let found = find_by_user_and_item(&ctx.pool, ctx.user_id.clone(), item_id)
        .await
        .expect("find_by_user_and_item after cascade");
    assert!(
        found.is_none(),
        "playback_state row must cascade away with its media item"
    );

    let user = crate::models::user::find_by_id(&ctx.pool, ctx.user_id.clone())
        .await
        .expect("user survives");
    assert_eq!(user.id, ctx.user_id);
}

#[tokio::test]
async fn deleting_user_cascades_playback_state_rows() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "user_cascade").await;

    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_id.clone(),
        500.0,
        1000.0,
        false,
        ctx.t,
    )
    .await;

    // Deleting the user must remove the playback row without erroring
    // (ON DELETE CASCADE — deliberately unlike collections' RESTRICT).
    crate::models::user::delete(&ctx.handle, ctx.user_id.clone())
        .await
        .expect("delete user");

    assert_eq!(
        snapshot(&ctx.pool, &ctx.user_id, &item_id)
            .await
            .unwrap()
            .revision,
        0
    );
    let found = find_by_user_and_item(&ctx.pool, ctx.user_id, item_id.clone())
        .await
        .expect("find_by_user_and_item after cascade");
    assert!(
        found.is_none(),
        "playback_state row must cascade away with its user"
    );

    let item = crate::models::media_item::find_by_id(&ctx.pool, item_id.clone())
        .await
        .expect("media item survives");
    assert_eq!(item.id, item_id);
}

#[tokio::test]
async fn upsert_for_nonexistent_user_rejected() {
    let ctx = setup().await;
    let item_id = insert_test_media_item(&ctx.handle, ctx.t, "bad_user").await;

    let err = upsert(
        &ctx.pool,
        &ctx.handle,
        &UpsertPlaybackState {
            user_id: UserId::new(),
            media_item_id: item_id.clone(),
            position_seconds: 100.0,
            duration_seconds: 1000.0,
            completion: CompletionUpdate::Set(false),
            updated_at: ctx.t,
        },
    )
    .await
    .expect_err("nonexistent user must be rejected");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );
}

#[tokio::test]
async fn upsert_for_nonexistent_item_rejected() {
    let ctx = setup().await;

    let err = upsert(
        &ctx.pool,
        &ctx.handle,
        &UpsertPlaybackState {
            user_id: ctx.user_id.clone(),
            media_item_id: ItemId::new(),
            position_seconds: 100.0,
            duration_seconds: 1000.0,
            completion: CompletionUpdate::Set(false),
            updated_at: ctx.t,
        },
    )
    .await
    .expect_err("nonexistent media item must be rejected");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );
}

#[tokio::test]
async fn stats_for_user_totals_only_completed_rows_and_zero_pads_months() {
    let ctx = setup().await;
    let item_a = insert_test_media_item(&ctx.handle, ctx.t, "stats_a").await;
    let item_b = insert_test_media_item(&ctx.handle, ctx.t, "stats_b").await;
    let item_c = insert_test_media_item(&ctx.handle, ctx.t, "stats_c").await;

    // Two completed rows (full-duration credit) + one in-progress row that
    // must NOT count.
    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_a,
        1000.0,
        3600.0,
        true,
        ctx.t,
    )
    .await;
    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_b,
        1000.0,
        1800.0,
        true,
        ctx.t,
    )
    .await;
    upsert_at(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        item_c,
        500.0,
        3600.0,
        false,
        ctx.t,
    )
    .await;

    let stats = stats_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .expect("stats");
    assert_eq!(stats.total_watched_seconds, 5400);
    assert_eq!(stats.total_completed_items, 2);
    assert_eq!(stats.monthly.len(), 6, "zero-padded last six months");
    assert!(stats.monthly.iter().all(|m| m.watched_seconds >= 0));
    assert!(
        stats.monthly.iter().any(|m| m.watched_seconds > 0),
        "current month carries the completed rows"
    );
}
