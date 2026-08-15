use crate::domain::{CollectionId, ItemId, UserId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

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
// Collection tests
// -----------------------------------------------------------------------

#[tokio::test]
async fn create_collection_round_trips() {
    let ctx = setup().await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Favorites".to_owned())
            .owner_user_id(ctx.user_id.clone())
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    assert_eq!(col.name, "Favorites");
    assert_eq!(col.owner_user_id, ctx.user_id);
    assert_eq!(col.created_at, ctx.t);
    assert_eq!(col.updated_at, ctx.t);
    assert!(!col.id.as_str().is_empty());

    let found = find_by_id(&ctx.pool, col.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, col.id);
    assert_eq!(found.name, "Favorites");
}

#[tokio::test]
async fn find_collection_by_id_not_found() {
    let ctx = setup().await;
    let missing = CollectionId::new();

    let err = find_by_id(&ctx.pool, missing.clone())
        .await
        .expect_err("should fail");

    assert!(
        matches!(&err, ModelError::CollectionNotFound(id) if id == missing.as_str()),
        "expected CollectionNotFound, got: {err:?}"
    );
}

#[tokio::test]
async fn find_collections_by_owner_id() {
    let ctx = setup().await;

    let _a = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("B List".to_owned())
            .owner_user_id(ctx.user_id.clone())
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert B List");

    let _b = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("A List".to_owned())
            .owner_user_id(ctx.user_id.clone())
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert A List");

    let all = find_by_owner_id(&ctx.pool, ctx.user_id)
        .await
        .expect("find_by_owner_id");

    assert_eq!(all.len(), 2);
    // Ordered by name.
    assert_eq!(all[0].name, "A List");
    assert_eq!(all[1].name, "B List");
}

#[tokio::test]
async fn find_collections_by_owner_id_returns_empty_when_none() {
    let ctx = setup().await;

    let all = find_by_owner_id(&ctx.pool, ctx.user_id)
        .await
        .expect("find_by_owner_id");

    assert!(all.is_empty());
}

#[tokio::test]
async fn update_collection_name() {
    let ctx = setup().await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Old Name".to_owned())
            .owner_user_id(ctx.user_id.clone())
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    let updated = update_name(&ctx.pool, &ctx.handle, col.id.clone(), "New Name")
        .await
        .expect("update_name");

    assert_eq!(updated.id, col.id);
    assert_eq!(updated.name, "New Name");
    assert_eq!(updated.owner_user_id, ctx.user_id);
    // created_at preserved.
    assert_eq!(updated.created_at, col.created_at);
    // updated_at advanced.
    assert!(
        updated.updated_at > col.updated_at,
        "updated_at should advance"
    );
}

#[tokio::test]
async fn update_nonexistent_collection_returns_not_found() {
    let ctx = setup().await;
    let missing = CollectionId::new();

    let err = update_name(&ctx.pool, &ctx.handle, missing.clone(), "Ghost")
        .await
        .expect_err("should fail");

    assert!(
        matches!(&err, ModelError::CollectionNotFound(id) if id == missing.as_str()),
        "expected CollectionNotFound, got: {err:?}"
    );
}

#[tokio::test]
async fn delete_collection_succeeds() {
    let ctx = setup().await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("To Delete".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    delete(&ctx.handle, col.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&ctx.pool, col.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::CollectionNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_collection_is_idempotent() {
    let ctx = setup().await;

    let result = delete(&ctx.handle, CollectionId::new()).await;
    assert!(
        result.is_ok(),
        "deleting a non-existent collection is idempotent"
    );
}

#[tokio::test]
async fn count_collections_by_owner() {
    let ctx = setup().await;

    let cnt = count_by_owner_id(&ctx.pool, ctx.user_id.clone())
        .await
        .expect("count");
    assert_eq!(cnt, 0);

    let _col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Only One".to_owned())
            .owner_user_id(ctx.user_id.clone())
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    let cnt = count_by_owner_id(&ctx.pool, ctx.user_id)
        .await
        .expect("count");
    assert_eq!(cnt, 1);
}

#[tokio::test]
async fn add_item_to_collection() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "add_test").await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Playlist".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    let item = add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(media_item_id.clone()),
            show_id: None,
            position: 0,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add item to collection");

    assert_eq!(item.collection_id, col.id);
    assert_eq!(item.media_item_id, Some(media_item_id));
    assert_eq!(item.position, 0);
    assert!(!item.id.as_str().is_empty());
}

#[tokio::test]
async fn add_duplicate_item_to_collection_rejected() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "dup_test").await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Dup Test".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(media_item_id.clone()),
            show_id: None,
            position: 0,
            created_at: ctx.t,
        },
    )
    .await
    .expect("first add should succeed");

    let err = add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id,
            media_item_id: Some(media_item_id),
            show_id: None,
            position: 1,
            created_at: ctx.t,
        },
    )
    .await
    .expect_err("duplicate should be rejected");

    assert!(
        matches!(&err, ModelError::DatabaseError(msg) if msg.contains("UNIQUE")),
        "expected DatabaseError with UNIQUE constraint, got: {err:?}"
    );
}

#[tokio::test]
async fn show_membership_round_trips_and_collapses_episodes() {
    let ctx = setup().await;
    let tv_lib =
        test_support::seed_library(&ctx.handle, "TV", crate::models::LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(&ctx.handle, &tv_lib.id, "Example Title", None).await;
    let season = test_support::seed_tv_season(&ctx.handle, &show.id, 1).await;
    let episode = crate::models::media_item::insert(
        &ctx.handle,
        &crate::models::NewMediaItem::builder()
            .library_id(tv_lib.id)
            .path("/test/tv/ep1.mkv")
            .size(1_000_000_000)
            .mtime(ctx.t)
            .season_id(Some(season.id))
            .episode_number(Some(1))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid episode"),
    )
    .await
    .expect("insert episode");

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Show Test".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: None,
            show_id: Some(show.id.clone()),
            position: 0,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add show");

    assert!(
        is_show_in_collection(&ctx.pool, col.id.clone(), show.id.clone())
            .await
            .expect("is show member")
    );
    assert!(
        !is_item_in_collection(&ctx.pool, col.id.clone(), episode.id.clone())
            .await
            .expect("episode is not a direct member")
    );

    // The mixed list surfaces the show, never the episode.
    let matches = find_mixed_by_collection_id_paginated(&ctx.pool, col.id.clone(), 0, 20, None)
        .await
        .expect("mixed members");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].result_kind, "show");
    assert_eq!(matches[0].result_id, show.id.to_string());

    // An episode membership collapses into its show — the count stays 1.
    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(episode.id.clone()),
            show_id: None,
            position: 1,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add episode");
    let count = count_items_by_collection_id(&ctx.pool, col.id.clone(), None)
        .await
        .expect("count");
    assert_eq!(count, 1, "episode membership collapses into its show");

    // The picker probe finds the collection for the show.
    let containing = find_collection_ids_containing(&ctx.pool, None, Some(&show.id))
        .await
        .expect("contains probe");
    assert!(containing.contains(&col.id));

    remove_show(&ctx.handle, col.id.clone(), show.id.clone())
        .await
        .expect("remove show");
    assert!(!is_show_in_collection(&ctx.pool, col.id, show.id)
        .await
        .expect("show no longer a direct member"));
}

#[tokio::test]
async fn remove_item_from_collection() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "remove_test").await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Remove Test".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(media_item_id.clone()),
            show_id: None,
            position: 0,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add item");

    remove_item(&ctx.handle, col.id.clone(), media_item_id.clone())
        .await
        .expect("remove item");

    let items = find_items_by_collection_id(&ctx.pool, col.id)
        .await
        .expect("find items");
    assert!(items.is_empty(), "collection should be empty after removal");
}

#[tokio::test]
async fn remove_item_idempotent() {
    let ctx = setup().await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Idempotent".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    // Removing a non-existent item should not error.
    let result = remove_item(&ctx.handle, col.id, ItemId::new()).await;
    assert!(
        result.is_ok(),
        "removing a non-existent item should be idempotent"
    );
}

#[tokio::test]
async fn update_item_position_idempotent_on_nonexistent_row() {
    let ctx = setup().await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Pos Idempotent".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    // Updating a position on a non-existent item should not error.
    let result = update_item_position(
        &ctx.handle,
        &UpdateItemPosition {
            collection_id: col.id,
            media_item_id: ItemId::new(),
            position: 42,
        },
    )
    .await;
    assert!(
        result.is_ok(),
        "update_item_position on a non-existent row should be idempotent"
    );
}

#[tokio::test]
async fn update_item_position_works() {
    let ctx = setup().await;
    let item_a = insert_test_media_item(&ctx.handle, ctx.t, "pos_a").await;
    let item_b = insert_test_media_item(&ctx.handle, ctx.t, "pos_b").await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Reorder Test".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(item_a.clone()),
            show_id: None,
            position: 0,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add item A");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(item_b.clone()),
            show_id: None,
            position: 1,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add item B");

    // Swap positions: A → 1, B → 0.
    update_item_position(
        &ctx.handle,
        &UpdateItemPosition {
            collection_id: col.id.clone(),
            media_item_id: item_a.clone(),
            position: 1,
        },
    )
    .await
    .expect("update position A");
    update_item_position(
        &ctx.handle,
        &UpdateItemPosition {
            collection_id: col.id.clone(),
            media_item_id: item_b.clone(),
            position: 0,
        },
    )
    .await
    .expect("update position B");

    let items = find_items_by_collection_id(&ctx.pool, col.id)
        .await
        .expect("find items");

    assert_eq!(items.len(), 2);
    // Now B should be first (position 0), A second (position 1).
    assert_eq!(items[0].media_item_id, Some(item_b));
    assert_eq!(items[0].position, 0);
    assert_eq!(items[1].media_item_id, Some(item_a));
    assert_eq!(items[1].position, 1);
}

#[tokio::test]
async fn reorder_items_in_transaction() {
    let ctx = setup().await;
    let item_a = insert_test_media_item(&ctx.handle, ctx.t, "reorder_a").await;
    let item_b = insert_test_media_item(&ctx.handle, ctx.t, "reorder_b").await;
    let item_c = insert_test_media_item(&ctx.handle, ctx.t, "reorder_c").await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Transaction Reorder".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(item_a.clone()),
            show_id: None,
            position: 0,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add A");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(item_b.clone()),
            show_id: None,
            position: 1,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add B");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(item_c.clone()),
            show_id: None,
            position: 2,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add C");

    // Reverse order: C→0, B→1, A→2.
    reorder_items(
        &ctx.handle,
        col.id.clone(),
        &[
            (item_c.clone(), 0),
            (item_b.clone(), 1),
            (item_a.clone(), 2),
        ],
    )
    .await
    .expect("reorder items");

    let items = find_items_by_collection_id(&ctx.pool, col.id)
        .await
        .expect("find items");

    assert_eq!(items.len(), 3);
    assert_eq!(items[0].media_item_id, Some(item_c));
    assert_eq!(items[0].position, 0);
    assert_eq!(items[1].media_item_id, Some(item_b));
    assert_eq!(items[1].position, 1);
    assert_eq!(items[2].media_item_id, Some(item_a));
    assert_eq!(items[2].position, 2);
}

#[tokio::test]
async fn find_items_by_collection_id_returns_empty_for_empty_collection() {
    let ctx = setup().await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Empty".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    let items = find_items_by_collection_id(&ctx.pool, col.id)
        .await
        .expect("find items");
    assert!(items.is_empty());
}

#[tokio::test]
async fn count_items_by_collection_id_works() {
    let ctx = setup().await;
    let item_a = insert_test_media_item(&ctx.handle, ctx.t, "count_a").await;
    let item_b = insert_test_media_item(&ctx.handle, ctx.t, "count_b").await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Count Test".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    assert_eq!(
        count_items_by_collection_id(&ctx.pool, col.id.clone(), None)
            .await
            .expect("count"),
        0
    );

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(item_a.clone()),
            show_id: None,
            position: 0,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add A");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(item_b.clone()),
            show_id: None,
            position: 1,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add B");

    assert_eq!(
        count_items_by_collection_id(&ctx.pool, col.id, None)
            .await
            .expect("count"),
        2
    );
}

#[tokio::test]
async fn collection_items_respect_content_restriction() {
    let ctx = setup().await;
    let allowed = insert_test_media_item(&ctx.handle, ctx.t, "restrict_ok").await;
    let restricted = insert_test_media_item(&ctx.handle, ctx.t, "restrict_no").await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Restriction Test".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    for (index, item_id) in [allowed.clone(), restricted.clone()]
        .into_iter()
        .enumerate()
    {
        add_item(
            &ctx.handle,
            &NewCollectionItem {
                collection_id: col.id.clone(),
                media_item_id: Some(item_id),
                show_id: None,
                position: index as i64,
                created_at: ctx.t,
            },
        )
        .await
        .expect("add item");
    }

    // The restricted item carries an R rating; the other has none.
    test_support::insert_media_metadata(
        &ctx.handle,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(restricted.clone())
            .title("Scary".to_owned())
            .content_rating(Some("R".to_owned()))
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    let restriction = crate::parental::ContentRestriction::from_max_rating("PG-13");

    let rows =
        find_mixed_by_collection_id_paginated(&ctx.pool, col.id.clone(), 0, 20, Some(&restriction))
            .await
            .expect("paginated members");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].result_kind, "item");
    assert_eq!(rows[0].result_id, allowed.to_string());

    let count = count_items_by_collection_id(&ctx.pool, col.id.clone(), Some(&restriction))
        .await
        .expect("filtered count");
    assert_eq!(count, 1);

    let unfiltered = count_items_by_collection_id(&ctx.pool, col.id, None)
        .await
        .expect("unfiltered count");
    assert_eq!(unfiltered, 2);
}

#[tokio::test]
async fn deleting_media_item_cascades_from_collection_items() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "cascade_test").await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Cascade Test".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(media_item_id.clone()),
            show_id: None,
            position: 0,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add item");

    // Delete the media item — the membership row should cascade.
    crate::models::media_item::delete(&ctx.handle, media_item_id.clone())
        .await
        .expect("delete media item");

    let found = find_by_id(&ctx.pool, col.id.clone())
        .await
        .expect("collection should survive");
    assert_eq!(found.name, "Cascade Test");

    // The collection should now be empty (membership row cascaded).
    let items = find_items_by_collection_id(&ctx.pool, col.id)
        .await
        .expect("find items");
    assert!(
        items.is_empty(),
        "collection should be empty after media item deletion"
    );
}

#[tokio::test]
async fn deleting_collection_cascades_its_items() {
    let ctx = setup().await;
    let media_item_id = insert_test_media_item(&ctx.handle, ctx.t, "col_cascade").await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("Will Be Deleted".to_owned())
            .owner_user_id(ctx.user_id)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    add_item(
        &ctx.handle,
        &NewCollectionItem {
            collection_id: col.id.clone(),
            media_item_id: Some(media_item_id.clone()),
            show_id: None,
            position: 0,
            created_at: ctx.t,
        },
    )
    .await
    .expect("add item");

    // Delete the collection — its items should cascade away.
    delete(&ctx.handle, col.id.clone())
        .await
        .expect("delete collection");

    // The media item should still exist (independent of the collection).
    let item = crate::models::media_item::find_by_id(&ctx.pool, media_item_id.clone())
        .await
        .expect("media item should survive");
    assert_eq!(item.id, media_item_id);
}

#[tokio::test]
async fn deleting_user_with_collections_rejected() {
    let ctx = setup().await;

    let col = insert(
        &ctx.handle,
        &NewCollection::builder()
            .name("User Dep".to_owned())
            .owner_user_id(ctx.user_id.clone())
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewCollection"),
    )
    .await
    .expect("insert collection");

    // The delete should fail on the foreign-key constraint (RESTRICT).
    let err = crate::models::user::delete(&ctx.handle, ctx.user_id)
        .await
        .expect_err("delete user should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );

    let found = find_by_id(&ctx.pool, col.id)
        .await
        .expect("collection should survive");
    assert_eq!(found.name, "User Dep");
}

#[test]
fn new_collection_builder_builds_valid_collection() {
    let t = test_support::now_secs();
    let owner = UserId::new();
    let col = NewCollection::builder()
        .name("Favorites")
        .owner_user_id(owner.clone())
        .created_at(t)
        .updated_at(t)
        .build()
        .expect("valid collection");

    assert_eq!(col.name(), "Favorites");
    assert_eq!(col.owner_user_id(), owner);
    assert_eq!(col.created_at(), t);
    assert_eq!(col.updated_at(), t);
}

#[test]
fn new_collection_builder_rejects_empty_name() {
    let t = test_support::now_secs();
    let err = NewCollection::builder()
        .name("")
        .owner_user_id(UserId::new())
        .created_at(t)
        .updated_at(t)
        .build()
        .expect_err("empty name must be rejected");
    assert!(matches!(err, ModelError::InvalidModel(_)));
}
