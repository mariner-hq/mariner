use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;
use uuid::Uuid;

use super::*;
use crate::models::LibraryType;
use crate::models::media_item::{self, NewMediaItem};
use crate::models::media_metadata::NewMediaMetadata;
use crate::test_support;
use crate::{GenreId, ItemId};
use mariner_types::ContentRestriction;
use std::sync::atomic::{AtomicU64, Ordering};

fn now() -> i64 {
    test_support::now_secs()
}

static NEXT_ITEM_ID: AtomicU64 = AtomicU64::new(0);

async fn insert_test_media_item(handle: &WriteActorHandle, t: i64) -> ItemId {
    let lib = test_support::seed_library(
        handle,
        &format!(
            "test_lib_genre_{}_{}",
            t,
            NEXT_ITEM_ID.fetch_add(1, Ordering::SeqCst)
        ),
        LibraryType::Movie,
        "",
    )
    .await;

    let item = media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/tmp/test.mkv".to_owned())
            .size(1024)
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

#[tokio::test]
async fn insert_and_find_genre() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    let genre = test_support::seed_genre(&db.handle, "Action").await;

    assert_eq!(genre.name, "Action");
    assert!(Uuid::parse_str(genre.id.as_str()).is_ok());

    let found = find_by_id(&pool, genre.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, genre.id);
    assert_eq!(found.name, "Action");
}

#[tokio::test]
async fn sync_catalog_is_idempotent_and_keeps_stable_ids() {
    let pool = test_support::test_pool().await;
    crate::write_actor::sync_genre_catalog(&pool)
        .await
        .expect("first sync");
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM genres")
        .fetch_one(&pool)
        .await
        .expect("count genres");
    assert_eq!(
        count as usize,
        mariner_types::GENRE_CONCEPTS.len(),
        "every catalog concept materialized"
    );
    let action = find_by_key(&pool, "action")
        .await
        .expect("find action")
        .expect("action exists");
    assert_eq!(action.name, "Action");

    crate::write_actor::sync_genre_catalog(&pool)
        .await
        .expect("second sync");
    let count_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM genres")
        .fetch_one(&pool)
        .await
        .expect("count genres after resync");
    assert_eq!(count_after, count, "resync does not duplicate rows");
    let action_after = find_by_key(&pool, "action")
        .await
        .expect("find action after resync")
        .expect("action exists after resync");
    assert_eq!(action_after.id, action.id, "resync preserves the UUID");
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let pool = test_support::test_pool().await;

    let missing = GenreId::new();
    let err = find_by_id(&pool, missing.clone())
        .await
        .expect_err("should fail");
    assert!(
        matches!(&err, ModelError::GenreNotFound(id) if id == &missing.to_string()),
        "expected GenreNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_by_name_returns_genre_when_found() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    test_support::seed_genre(&db.handle, "Comedy").await;

    let found = find_by_name(&pool, "Comedy").await.expect("find_by_name");
    assert!(found.is_some());
    assert_eq!(found.unwrap().name, "Comedy");
}

#[tokio::test]
async fn find_by_name_returns_none_when_not_found() {
    let pool = test_support::test_pool().await;

    let found = find_by_name(&pool, "NonexistentGenre")
        .await
        .expect("find_by_name");
    assert!(found.is_none());
}

#[tokio::test]
async fn insert_duplicate_genre_key_rejected() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let t = now();

    test_support::seed_genre(&db.handle, "Drama").await;

    let err = test_support::insert_genre(
        &db.handle,
        &NewGenre {
            key: "drama".to_owned(),
            name: "Drama Duplicate".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect_err("duplicate key should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("unique") || msg.contains("constraint"),
        "expected unique constraint error, got: {err}"
    );
}

#[tokio::test]
async fn delete_genre_succeeds() {
    let db = test_support::test_db().await;

    let genre = test_support::seed_genre(&db.handle, "Horror").await;

    delete(&db.handle, genre.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&db.pool, genre.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::GenreNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_genre_is_noop() {
    let db = test_support::test_db().await;
    delete(&db.handle, GenreId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn tag_item_with_genre() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;
    let genre = test_support::seed_genre(&db.handle, "Sci-Fi").await;

    let tag = test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag item");

    assert_eq!(tag.media_item_id, item_id);
    assert_eq!(tag.genre_id, genre.id);

    let genres = find_genres_for_item(&pool, item_id)
        .await
        .expect("find genres");
    assert_eq!(genres.len(), 1);
    assert_eq!(genres[0].name, "Science Fiction");
}

#[tokio::test]
async fn tag_item_with_multiple_genres() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;

    let action = test_support::seed_genre(&db.handle, "Action").await;

    let comedy = test_support::seed_genre(&db.handle, "Comedy").await;

    let _ = test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: action.id,
            created_at: t,
        },
    )
    .await
    .expect("tag Action");
    let _ = test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: comedy.id,
            created_at: t,
        },
    )
    .await
    .expect("tag Comedy");

    let genres = find_genres_for_item(&pool, item_id)
        .await
        .expect("find genres");
    assert_eq!(genres.len(), 2);

    let names: Vec<&str> = genres.iter().map(|g| g.name.as_str()).collect();
    assert!(names.contains(&"Action"));
    assert!(names.contains(&"Comedy"));
}

#[tokio::test]
async fn duplicate_tag_rejected() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;
    let genre = test_support::seed_genre(&db.handle, "Thriller").await;

    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("first tag");

    let err = test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_id,
            genre_id: genre.id,
            created_at: t,
        },
    )
    .await
    .expect_err("duplicate should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("unique") || msg.contains("constraint"),
        "expected unique constraint error, got: {err}"
    );
}

#[tokio::test]
async fn untag_item_removes_tag() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;
    let genre = test_support::seed_genre(&db.handle, "Adventure").await;

    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag item");

    let removed = test_support::untag_genre(&db.handle, item_id.clone(), genre.id.clone())
        .await
        .expect("untag item");
    assert!(removed, "expected a row to be deleted");

    let genres = find_genres_for_item(&pool, item_id)
        .await
        .expect("find genres");
    assert!(genres.is_empty(), "expected no genres after untag");
}

#[tokio::test]
async fn untag_nonexistent_tag_is_idempotent() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;
    let genre = test_support::seed_genre(&db.handle, "Animation").await;

    let removed = test_support::untag_genre(&db.handle, item_id, genre.id)
        .await
        .expect("untag item");
    assert!(!removed, "expected no row to be deleted");
}

#[tokio::test]
async fn find_items_by_genre_returns_tagged_items() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_a = insert_test_media_item(&db.handle, t).await;
    let item_b = insert_test_media_item(&db.handle, t).await;

    let genre = test_support::seed_genre(&db.handle, "Musical").await;

    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_a.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag A");
    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_b.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag B");

    let item_ids = find_item_ids_by_genre(
        &pool,
        &FindItemsByGenreParams {
            genre_id: genre.id,
            offset: 0,
            limit: 100,
        },
    )
    .await
    .expect("find items by genre");
    assert_eq!(item_ids.len(), 2);
    assert!(item_ids.contains(&item_a));
    assert!(item_ids.contains(&item_b));
}

#[tokio::test]
async fn find_items_by_genre_returns_empty_when_no_tags() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    let genre = test_support::seed_genre(&db.handle, "Documentary").await;

    let item_ids = find_item_ids_by_genre(
        &pool,
        &FindItemsByGenreParams {
            genre_id: genre.id,
            offset: 0,
            limit: 100,
        },
    )
    .await
    .expect("find items by genre");
    assert!(item_ids.is_empty());
}

#[tokio::test]
async fn count_items_by_genre_works() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item = insert_test_media_item(&db.handle, t).await;
    let genre = test_support::seed_genre(&db.handle, "Western").await;

    assert_eq!(
        count_items_by_genre(&pool, genre.id.clone(), None)
            .await
            .expect("count"),
        0,
        "no items yet"
    );

    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item,
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag");

    assert_eq!(
        count_items_by_genre(&pool, genre.id, None)
            .await
            .expect("count"),
        1,
        "one item tagged"
    );
}

#[tokio::test]
async fn count_items_by_genre_respects_content_restriction() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let allowed = insert_test_media_item(&db.handle, t).await;
    let restricted = insert_test_media_item(&db.handle, t).await;
    let genre = test_support::seed_genre(&db.handle, "Sci-Fi").await;

    for item_id in [allowed, restricted.clone()] {
        test_support::tag_genre(
            &db.handle,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id.clone(),
                created_at: t,
            },
        )
        .await
        .expect("tag item");
    }

    // Only the restricted item gets an R rating.
    test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(restricted)
            .title("Scary".to_owned())
            .content_rating(Some("R".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    let restriction = ContentRestriction::from_max_rating("PG-13");
    let filtered = count_items_by_genre(&pool, genre.id.clone(), Some(&restriction))
        .await
        .expect("filtered count");
    assert_eq!(
        filtered, 1,
        "restricted item must not count towards the total"
    );

    let unfiltered = count_items_by_genre(&pool, genre.id, None)
        .await
        .expect("unfiltered count");
    assert_eq!(unfiltered, 2);
}

#[tokio::test]
async fn find_items_by_genre_paginates_correctly() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let genre = test_support::seed_genre(&db.handle, "Paginated").await;

    let mut item_ids = Vec::with_capacity(5);
    for _ in 0..5 {
        let item_id = insert_test_media_item(&db.handle, t).await;
        test_support::tag_genre(
            &db.handle,
            &NewMediaItemGenre {
                media_item_id: item_id.clone(),
                genre_id: genre.id.clone(),
                created_at: t,
            },
        )
        .await
        .expect("tag item");
        item_ids.push(item_id);
    }

    assert_eq!(
        count_items_by_genre(&pool, genre.id.clone(), None)
            .await
            .expect("count"),
        5
    );

    let page1 = find_item_ids_by_genre(
        &pool,
        &FindItemsByGenreParams {
            genre_id: genre.id.clone(),
            offset: 0,
            limit: 2,
        },
    )
    .await
    .expect("page 1");
    assert_eq!(page1.len(), 2);

    let page2 = find_item_ids_by_genre(
        &pool,
        &FindItemsByGenreParams {
            genre_id: genre.id.clone(),
            offset: 2,
            limit: 2,
        },
    )
    .await
    .expect("page 2");
    assert_eq!(page2.len(), 2);

    let page3 = find_item_ids_by_genre(
        &pool,
        &FindItemsByGenreParams {
            genre_id: genre.id.clone(),
            offset: 4,
            limit: 2,
        },
    )
    .await
    .expect("page 3");
    assert_eq!(page3.len(), 1);

    let page4 = find_item_ids_by_genre(
        &pool,
        &FindItemsByGenreParams {
            genre_id: genre.id,
            offset: 6,
            limit: 2,
        },
    )
    .await
    .expect("page 4");
    assert!(page4.is_empty());

    // Pages must be disjoint and cover exactly the 5 tagged items; ids are
    // UUIDs, so only the pagination contract (sizes, disjointness,
    // completeness) is pinned.
    let mut seen: Vec<ItemId> = page1
        .into_iter()
        .chain(page2)
        .chain(page3)
        .collect::<Vec<_>>();
    seen.sort();
    let mut expected = item_ids.clone();
    expected.sort();
    assert_eq!(seen, expected);
}

#[tokio::test]
async fn deleting_media_item_removes_genre_tags_but_not_genre() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;
    let genre = test_support::seed_genre(&db.handle, "Crime").await;

    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag item");

    media_item::delete(&db.handle, item_id)
        .await
        .expect("delete media item");

    let found = find_by_id(&pool, genre.id.clone())
        .await
        .expect("genre still exists");
    assert_eq!(found.name, "Crime", "genre row must survive item deletion");

    let item_ids = find_item_ids_by_genre(
        &pool,
        &FindItemsByGenreParams {
            genre_id: genre.id,
            offset: 0,
            limit: 100,
        },
    )
    .await
    .expect("find items by genre");
    assert!(
        item_ids.is_empty(),
        "genre tags should cascade-delete with the item"
    );
}

#[tokio::test]
async fn deleting_genre_cascades_its_tags() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;
    let genre = test_support::seed_genre(&db.handle, "Fantasy").await;

    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag item");

    delete(&db.handle, genre.id.clone())
        .await
        .expect("delete genre");

    let err = find_by_id(&pool, genre.id)
        .await
        .expect_err("genre deleted");
    assert!(matches!(&err, ModelError::GenreNotFound(_)));

    let item = media_item::find_by_id(&pool, item_id.clone())
        .await
        .expect("media item still exists");
    assert_eq!(item.id, item_id, "deleting a genre must not delete items");
}

#[tokio::test]
async fn find_by_names_returns_existing_genres() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let _g1 = test_support::insert_genre(
        &db.handle,
        &NewGenre {
            key: mariner_types::resolve_genre(None, "action").key,
            name: "action".into(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert action");

    let _g2 = test_support::insert_genre(
        &db.handle,
        &NewGenre {
            key: mariner_types::resolve_genre(None, "drama").key,
            name: "drama".into(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert drama");

    let names: Vec<String> = vec!["action".into(), "comedy".into(), "drama".into()];
    let found = find_by_names(&pool, &names).await.expect("batch lookup");

    assert_eq!(found.len(), 2);
    let found_names: Vec<&str> = found.iter().map(|g| g.name.as_str()).collect();
    assert!(found_names.contains(&"action"));
    assert!(found_names.contains(&"drama"));
    assert!(!found_names.contains(&"comedy"));
}

#[tokio::test]
async fn find_by_names_empty_input_returns_empty() {
    let pool = test_support::test_pool().await;
    let found = find_by_names(&pool, &[]).await.expect("empty lookup");
    assert!(found.is_empty());
}

#[tokio::test]
async fn insert_batch_creates_multiple_genres() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let genres = vec![
        NewGenre {
            key: mariner_types::resolve_genre(None, "sci-fi").key,
            name: "sci-fi".into(),
            created_at: t,
            updated_at: t,
        },
        NewGenre {
            key: mariner_types::resolve_genre(None, "horror").key,
            name: "horror".into(),
            created_at: t,
            updated_at: t,
        },
    ];

    let inserted = test_support::insert_genres_batch(&db.handle, &genres)
        .await
        .expect("batch insert");
    assert_eq!(inserted.len(), 2);

    let found = find_by_names(&pool, &["sci-fi".into(), "horror".into()])
        .await
        .expect("verify");
    assert_eq!(found.len(), 2);
}

#[tokio::test]
async fn insert_batch_empty_input_returns_empty() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    let inserted = test_support::insert_genres_batch(&db.handle, &[])
        .await
        .expect("empty batch");
    assert!(inserted.is_empty());
}

#[tokio::test]
async fn tag_items_batch_tags_multiple_genres() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let _lib =
        test_support::seed_library(&db.handle, "test-tag-batch", LibraryType::Movie, "").await;

    let item_id = insert_test_media_item(&db.handle, t).await;

    let g1 = test_support::insert_genre(
        &db.handle,
        &NewGenre {
            key: mariner_types::resolve_genre(None, "tag-a").key,
            name: "tag-a".into(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre a");
    let g2 = test_support::insert_genre(
        &db.handle,
        &NewGenre {
            key: mariner_types::resolve_genre(None, "tag-b").key,
            name: "tag-b".into(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre b");

    let tags = vec![
        NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: g1.id,
            created_at: t,
        },
        NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: g2.id,
            created_at: t,
        },
    ];

    test_support::tag_genres_batch(&db.handle, &tags)
        .await
        .expect("batch tag");

    let item_genres = find_genres_for_item(&pool, item_id)
        .await
        .expect("find genres");
    assert_eq!(item_genres.len(), 2);
}

#[tokio::test]
async fn tag_items_batch_empty_input_is_noop() {
    let db = test_support::test_db().await;
    let _pool = db.pool.clone();
    test_support::tag_genres_batch(&db.handle, &[])
        .await
        .expect("empty batch tag");
}

#[tokio::test]
async fn full_batch_write_cycle_clear_insert_tag() {
    // The full write cycle: clear, batch lookup, batch insert, batch tag.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;

    let stale = test_support::insert_genre(
        &db.handle,
        &NewGenre {
            key: mariner_types::resolve_genre(None, "stale").key,
            name: "stale".into(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert stale");
    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: stale.id,
            created_at: t,
        },
    )
    .await
    .expect("tag stale");

    db.handle
        .delete(
            crate::write_actor::WritePriority::Low,
            crate::write_actor::TableName::GenreTags,
            vec!["media_item_id"],
            vec![crate::write_actor::SqlValue::text(item_id.to_string())],
        )
        .await
        .expect("clear genres");

    let names = vec!["fresh-a".to_string(), "fresh-b".to_string()];
    let existing = find_by_names(&pool, &names).await.expect("find");
    assert!(existing.is_empty(), "no genres should exist yet");

    let new_genres: Vec<NewGenre> = names
        .iter()
        .map(|n| NewGenre {
            key: mariner_types::resolve_genre(None, n).key,
            name: n.clone(),
            created_at: t,
            updated_at: t,
        })
        .collect();
    let inserted = test_support::insert_genres_batch(&db.handle, &new_genres)
        .await
        .expect("batch insert");
    assert_eq!(inserted.len(), 2);

    let tags: Vec<NewMediaItemGenre> = inserted
        .iter()
        .map(|g| NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: g.id.clone(),
            created_at: t,
        })
        .collect();
    test_support::tag_genres_batch(&db.handle, &tags)
        .await
        .expect("batch tag");

    let item_genres = find_genres_for_item(&pool, item_id).await.expect("find");
    let result_names: Vec<&str> = item_genres.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(result_names.len(), 2);
    assert!(result_names.contains(&"fresh-a"));
    assert!(result_names.contains(&"fresh-b"));
    assert!(!result_names.contains(&"stale"));
}
