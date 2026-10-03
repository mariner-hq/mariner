use crate::test_support;

#[tokio::test]
async fn insert_and_find_recent_orders_newest_first() {
    let pool = test_support::test_pool().await;

    test_support::seed_activity_feed_entry(
        &pool,
        "stream.started",
        r#"{"event":"stream.started"}"#,
        1000,
    )
    .await;
    test_support::seed_activity_feed_entry(
        &pool,
        "library.scanned",
        r#"{"event":"library.scanned"}"#,
        3000,
    )
    .await;
    test_support::seed_activity_feed_entry(
        &pool,
        "stream.started",
        r#"{"event":"stream.started"}"#,
        2000,
    )
    .await;

    let recent = super::repo::find_recent(&pool, 0, 10, None).await.unwrap();
    assert_eq!(recent.len(), 3);
    assert_eq!(recent[0].event_name, "library.scanned", "newest first");
    assert_eq!(recent[0].created_at, 3000);
    assert_eq!(recent[1].event_name, "stream.started");
    assert_eq!(recent[1].created_at, 2000);
    assert_eq!(recent[2].created_at, 1000);
}

#[tokio::test]
async fn find_recent_honors_pagination() {
    let pool = test_support::test_pool().await;
    for t in [1000, 2000, 3000, 4000] {
        test_support::seed_activity_feed_entry(
            &pool,
            "stream.started",
            r#"{"event":"stream.started"}"#,
            t,
        )
        .await;
    }

    let page1 = super::repo::find_recent(&pool, 0, 2, None).await.unwrap();
    assert_eq!(page1.len(), 2);
    assert_eq!(page1[0].created_at, 4000);
    assert_eq!(page1[1].created_at, 3000);

    let page2 = super::repo::find_recent(&pool, 2, 2, None).await.unwrap();
    assert_eq!(page2.len(), 2);
    assert_eq!(page2[0].created_at, 2000);
    assert_eq!(page2[1].created_at, 1000);

    let past_end = super::repo::find_recent(&pool, 10, 2, None).await.unwrap();
    assert!(past_end.is_empty());
}

#[tokio::test]
async fn count_reflects_inserted_rows() {
    let pool = test_support::test_pool().await;
    assert_eq!(super::repo::count(&pool, None).await.unwrap(), 0);

    test_support::seed_activity_feed_entry(
        &pool,
        "stream.started",
        r#"{"event":"stream.started"}"#,
        1000,
    )
    .await;
    test_support::seed_activity_feed_entry(
        &pool,
        "stream.started",
        r#"{"event":"stream.started"}"#,
        2000,
    )
    .await;

    assert_eq!(super::repo::count(&pool, None).await.unwrap(), 2);
}

#[tokio::test]
async fn delete_older_than_removes_only_old_rows() {
    let pool = test_support::test_pool().await;
    test_support::seed_activity_feed_entry(
        &pool,
        "stream.started",
        r#"{"event":"stream.started"}"#,
        1000,
    )
    .await;
    test_support::seed_activity_feed_entry(
        &pool,
        "stream.started",
        r#"{"event":"stream.started"}"#,
        2000,
    )
    .await;
    test_support::seed_activity_feed_entry(
        &pool,
        "stream.started",
        r#"{"event":"stream.started"}"#,
        3000,
    )
    .await;

    let deleted = super::repo::delete_older_than(&pool, 2500).await.unwrap();
    assert_eq!(deleted, 2, "rows at 1000 and 2000 pruned");
    let remaining = super::repo::find_recent(&pool, 0, 10, None).await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].created_at, 3000);
}

#[tokio::test]
async fn delete_beyond_newest_keeps_only_the_cap() {
    let pool = test_support::test_pool().await;
    for t in [1000, 2000, 3000, 4000, 5000] {
        test_support::seed_activity_feed_entry(
            &pool,
            "stream.started",
            r#"{"event":"stream.started"}"#,
            t,
        )
        .await;
    }

    let deleted = super::repo::delete_beyond_newest(&pool, 2).await.unwrap();
    assert_eq!(deleted, 3, "oldest three rows pruned");
    let remaining = super::repo::find_recent(&pool, 0, 10, None).await.unwrap();
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[0].created_at, 5000, "newest kept");
    assert_eq!(remaining[1].created_at, 4000);
}
