use crate::domain::{ItemId, UserId};
use sqlx::SqlitePool;

use super::*;
use crate::test_support;

// -----------------------------------------------------------------------
// Helpers: test users and media items
// -----------------------------------------------------------------------

struct TestContext {
    db: test_support::TestDb,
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
        db,
    }
}

/// Helper: insert a library and a media item, returning the media_item_id.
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

// -----------------------------------------------------------------------
// Favorite tests
// -----------------------------------------------------------------------

#[tokio::test]
async fn add_favorite_round_trips() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "roundtrip").await;

    let fav = add(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        media_item_id.clone(),
    )
    .await
    .expect("add favorite");

    assert_eq!(fav.user_id, ctx.user_id);
    assert_eq!(fav.media_item_id, media_item_id);
    assert!(
        !fav.id.as_str().is_empty(),
        "favorite should get a generated id"
    );
    // created_at is bound by the repository — assert it is a recent
    // timestamp rather than an exact value (a test may straddle a second
    // boundary between setup and add).
    let now_after = test_support::now_secs();
    assert!(
        (ctx.t..=now_after).contains(&fav.created_at),
        "created_at {} out of range [{}, {}]",
        fav.created_at,
        ctx.t,
        now_after
    );

    assert!(is_favorited(&ctx.pool, ctx.user_id, media_item_id)
        .await
        .expect("is_favorited"));
}

#[tokio::test]
async fn add_duplicate_favorite_is_noop() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "dup").await;

    let first = add(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        media_item_id.clone(),
    )
    .await
    .expect("first add");

    // MAR-022 chose the no-op: adding something twice is not an error.
    let second = add(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        media_item_id.clone(),
    )
    .await
    .expect("duplicate add must not error");

    // The same row is returned — no second row was created.
    assert_eq!(second.id, first.id);
    assert_eq!(second.created_at, first.created_at);

    let all = list_for_user(&ctx.pool, ctx.user_id)
        .await
        .expect("list_for_user");
    assert_eq!(all.len(), 1, "duplicate add must not create a second row");
}

#[tokio::test]
async fn remove_favorite_removes_row() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "remove").await;

    add(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        media_item_id.clone(),
    )
    .await
    .expect("add");
    assert!(
        is_favorited(&ctx.pool, ctx.user_id.clone(), media_item_id.clone())
            .await
            .expect("favorited")
    );

    remove(&ctx.handle, ctx.user_id.clone(), media_item_id.clone())
        .await
        .expect("remove");

    assert!(
        !is_favorited(&ctx.pool, ctx.user_id.clone(), media_item_id.clone())
            .await
            .expect("not favorited")
    );
    let all = list_for_user(&ctx.pool, ctx.user_id)
        .await
        .expect("list_for_user");
    assert!(all.is_empty(), "favorite list should be empty after remove");
}

#[tokio::test]
async fn remove_favorite_is_idempotent() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "idem").await;

    // Removing a pair that was never favorited must not error.
    remove(&ctx.handle, ctx.user_id.clone(), media_item_id.clone())
        .await
        .expect("removing a non-existent favorite is idempotent");

    // Removing twice must also succeed.
    add(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        media_item_id.clone(),
    )
    .await
    .expect("add");
    remove(&ctx.handle, ctx.user_id.clone(), media_item_id.clone())
        .await
        .expect("remove 1");
    remove(&ctx.handle, ctx.user_id, media_item_id)
        .await
        .expect("remove 2");
}

#[tokio::test]
async fn is_favorited_false_when_never_added() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "never").await;

    assert!(!is_favorited(&ctx.pool, ctx.user_id, media_item_id)
        .await
        .expect("is_favorited"));
}

#[tokio::test]
async fn list_for_user_returns_only_that_users_favorites() {
    let ctx = setup().await;
    let other_user = test_support::seed_user(&ctx.db.handle, "otheruser", false).await;
    let other_user_id = other_user.id;

    let item_a = insert_test_media_item(&ctx.handle, ctx.t, "user_a").await;
    let item_b = insert_test_media_item(&ctx.handle, ctx.t, "user_b").await;

    // Alice favorites A; Bob favorites B.
    add(&ctx.pool, &ctx.handle, ctx.user_id.clone(), item_a.clone())
        .await
        .expect("alice add");
    add(
        &ctx.pool,
        &ctx.handle,
        other_user_id.clone(),
        item_b.clone(),
    )
    .await
    .expect("bob add");

    let alice_favs = list_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .expect("alice list");
    assert_eq!(alice_favs.len(), 1);
    assert_eq!(alice_favs[0].user_id, ctx.user_id);
    assert_eq!(alice_favs[0].media_item_id, item_a);

    let bob_favs = list_for_user(&ctx.pool, other_user_id.clone())
        .await
        .expect("bob list");
    assert_eq!(bob_favs.len(), 1);
    assert_eq!(bob_favs[0].user_id, other_user_id);
    assert_eq!(bob_favs[0].media_item_id, item_b);
}

#[tokio::test]
async fn list_for_user_returns_empty_when_none() {
    let ctx = setup().await;

    let all = list_for_user(&ctx.pool, ctx.user_id)
        .await
        .expect("list_for_user");
    assert!(all.is_empty());
}

#[tokio::test]
async fn list_for_user_orders_newest_first() {
    let ctx = setup().await;
    let item_a = insert_test_media_item(&ctx.handle, ctx.t, "order_a").await;
    let item_b = insert_test_media_item(&ctx.handle, ctx.t, "order_b").await;

    add(&ctx.pool, &ctx.handle, ctx.user_id.clone(), item_a.clone())
        .await
        .expect("add A");
    add(&ctx.pool, &ctx.handle, ctx.user_id.clone(), item_b.clone())
        .await
        .expect("add B");

    let all = list_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .expect("list_for_user");
    assert_eq!(all.len(), 2);
    // Newest first: timestamps never increase down the list. Both rows were
    // created within the same second here, so their relative order is
    // unspecified — the old `id DESC` tiebreak used to be insertion order
    // (AUTOINCREMENT); UUID row ids have no ordering.
    assert!(all[0].created_at >= all[1].created_at);
    let mut items: Vec<ItemId> = all.into_iter().map(|f| f.media_item_id).collect();
    items.sort();
    let mut expected = vec![item_a, item_b];
    expected.sort();
    assert_eq!(items, expected);
}

// -----------------------------------------------------------------------
// CASCADE behavioural tests
// -----------------------------------------------------------------------

#[tokio::test]
async fn deleting_user_cascades_favorite_rows() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "user_cascade").await;

    add(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        media_item_id.clone(),
    )
    .await
    .expect("add");

    // Deleting the user must remove the favorite row without erroring
    // (ON DELETE CASCADE — deliberately unlike collections' RESTRICT).
    crate::models::user::delete(&ctx.handle, ctx.user_id.clone())
        .await
        .expect("delete user");

    // The favorite row is gone — list_for_user reads by the (now orphaned)
    // id value and returns nothing.
    let favs = list_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .expect("list after cascade");
    assert!(
        favs.is_empty(),
        "favorite row must cascade away with its user"
    );

    // The media item is independent of the user and survives.
    let item = crate::models::media_item::find_by_id(&ctx.pool, media_item_id.clone())
        .await
        .expect("media item survives");
    assert_eq!(item.id, media_item_id);
}

#[tokio::test]
async fn deleting_media_item_cascades_favorite_rows() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "item_cascade").await;

    add(
        &ctx.pool,
        &ctx.handle,
        ctx.user_id.clone(),
        media_item_id.clone(),
    )
    .await
    .expect("add");

    // Deleting the media item must remove the favorite row without erroring.
    crate::models::media_item::delete(&ctx.handle, media_item_id.clone())
        .await
        .expect("delete media item");

    assert!(
        !is_favorited(&ctx.pool, ctx.user_id.clone(), media_item_id.clone())
            .await
            .expect("is_favorited after cascade")
    );
    let favs = list_for_user(&ctx.pool, ctx.user_id.clone())
        .await
        .expect("list after cascade");
    assert!(
        favs.is_empty(),
        "favorite row must cascade away with its media item"
    );

    // The user is independent of the media item and survives.
    let user = crate::models::user::find_by_id(&ctx.pool, ctx.user_id.clone())
        .await
        .expect("user survives");
    assert_eq!(user.id, ctx.user_id);
}

// -----------------------------------------------------------------------
// FK enforcement — OR IGNORE must not swallow FOREIGN KEY violations
// -----------------------------------------------------------------------

#[tokio::test]
async fn add_favorite_for_nonexistent_user_rejected() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "bad_user").await;

    let err = add(&ctx.pool, &ctx.handle, UserId::new(), media_item_id)
        .await
        .expect_err("nonexistent user must be rejected");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );
}

#[tokio::test]
async fn add_favorite_for_nonexistent_item_rejected() {
    let ctx = setup().await;

    let err = add(&ctx.pool, &ctx.handle, ctx.user_id, ItemId::new())
        .await
        .expect_err("nonexistent media item must be rejected");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );
}
