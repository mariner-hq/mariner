use crate::models::error::ModelError;
use uuid::Uuid;

use super::*;
use crate::domain::{GenreId, ItemId};
use crate::models::media_item::{self, NewMediaItem};
use crate::models::media_metadata::{self, NewMediaMetadata};
use crate::models::NewLibrary;
use crate::models::{library, LibraryType};
use crate::parental::ContentRestriction;
use crate::test_support;
use std::sync::atomic::{AtomicU64, Ordering};

fn now() -> i64 {
    test_support::now_secs()
}

static NEXT_ITEM_ID: AtomicU64 = AtomicU64::new(0);

/// Helper: insert a media item in a temporary library and return its id.
async fn insert_test_media_item(pool: &sqlx::SqlitePool, t: i64) -> ItemId {
    let lib = library::insert(
        pool,
        &NewLibrary {
            name: format!(
                "test_lib_genre_{}_{}",
                t,
                NEXT_ITEM_ID.fetch_add(1, Ordering::SeqCst)
            ),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert test library");

    let item = media_item::insert(
        pool,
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

// -----------------------------------------------------------------------
// Genre CRUD
// -----------------------------------------------------------------------

#[tokio::test]
async fn insert_and_find_genre() {
    let pool = test_support::test_pool().await;
    let t = now();

    let genre = insert(
        &pool,
        &NewGenre {
            name: "Action".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    assert_eq!(genre.name, "Action");
    assert!(Uuid::parse_str(genre.id.as_str()).is_ok());

    let found = find_by_id(&pool, genre.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, genre.id);
    assert_eq!(found.name, "Action");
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
    let pool = test_support::test_pool().await;
    let t = now();

    insert(
        &pool,
        &NewGenre {
            name: "Comedy".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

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
async fn insert_duplicate_genre_name_rejected() {
    let pool = test_support::test_pool().await;
    let t = now();

    insert(
        &pool,
        &NewGenre {
            name: "Drama".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("first insert");

    let err = insert(
        &pool,
        &NewGenre {
            name: "Drama".to_owned(),
            created_at: t,
            updated_at: t,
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
async fn delete_genre_succeeds() {
    let pool = test_support::test_pool().await;
    let t = now();

    let genre = insert(
        &pool,
        &NewGenre {
            name: "Horror".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    delete(&pool, genre.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&pool, genre.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::GenreNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_genre_is_noop() {
    let pool = test_support::test_pool().await;
    delete(&pool, GenreId::new())
        .await
        .expect("delete of missing id should be Ok");
}

// -----------------------------------------------------------------------
// Tagging operations
// -----------------------------------------------------------------------

#[tokio::test]
async fn tag_item_with_genre() {
    let pool = test_support::test_pool().await;
    let t = now();

    let item_id = insert_test_media_item(&pool, t).await;
    let genre = insert(
        &pool,
        &NewGenre {
            name: "Sci-Fi".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    let tag = tag_item(
        &pool,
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
    assert_eq!(genres[0].name, "Sci-Fi");
}

#[tokio::test]
async fn tag_item_with_multiple_genres() {
    let pool = test_support::test_pool().await;
    let t = now();

    let item_id = insert_test_media_item(&pool, t).await;

    let action = insert(
        &pool,
        &NewGenre {
            name: "Action".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert Action");

    let comedy = insert(
        &pool,
        &NewGenre {
            name: "Comedy".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert Comedy");

    let _ = tag_item(
        &pool,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: action.id,
            created_at: t,
        },
    )
    .await
    .expect("tag Action");
    let _ = tag_item(
        &pool,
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
    let pool = test_support::test_pool().await;
    let t = now();

    let item_id = insert_test_media_item(&pool, t).await;
    let genre = insert(
        &pool,
        &NewGenre {
            name: "Thriller".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    tag_item(
        &pool,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("first tag");

    let err = tag_item(
        &pool,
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
    let pool = test_support::test_pool().await;
    let t = now();

    let item_id = insert_test_media_item(&pool, t).await;
    let genre = insert(
        &pool,
        &NewGenre {
            name: "Adventure".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    tag_item(
        &pool,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag item");

    let removed = untag_item(&pool, item_id.clone(), genre.id.clone())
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
    let pool = test_support::test_pool().await;
    let t = now();

    let item_id = insert_test_media_item(&pool, t).await;
    let genre = insert(
        &pool,
        &NewGenre {
            name: "Animation".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    // Untag without ever tagging.
    let removed = untag_item(&pool, item_id, genre.id)
        .await
        .expect("untag item");
    assert!(!removed, "expected no row to be deleted");
}

// -----------------------------------------------------------------------
// Reverse lookup: find items by genre
// -----------------------------------------------------------------------

#[tokio::test]
async fn find_items_by_genre_returns_tagged_items() {
    let pool = test_support::test_pool().await;
    let t = now();

    let item_a = insert_test_media_item(&pool, t).await;
    let item_b = insert_test_media_item(&pool, t).await;

    let genre = insert(
        &pool,
        &NewGenre {
            name: "Musical".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    tag_item(
        &pool,
        &NewMediaItemGenre {
            media_item_id: item_a.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag A");
    tag_item(
        &pool,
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
    let pool = test_support::test_pool().await;
    let t = now();

    let genre = insert(
        &pool,
        &NewGenre {
            name: "Documentary".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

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
    let pool = test_support::test_pool().await;
    let t = now();

    let item = insert_test_media_item(&pool, t).await;
    let genre = insert(
        &pool,
        &NewGenre {
            name: "Western".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    assert_eq!(
        count_items_by_genre(&pool, genre.id.clone(), None)
            .await
            .expect("count"),
        0,
        "no items yet"
    );

    tag_item(
        &pool,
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
    let pool = test_support::test_pool().await;
    let t = now();

    let allowed = insert_test_media_item(&pool, t).await;
    let restricted = insert_test_media_item(&pool, t).await;
    let genre = insert(
        &pool,
        &NewGenre {
            name: "Sci-Fi".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    for item_id in [allowed, restricted.clone()] {
        tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id.clone(),
                created_at: t,
            },
        )
        .await
        .expect("tag item");
    }

    // Give the restricted item an R rating; leave the other unrated.
    media_metadata::insert(
        &pool,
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
    let pool = test_support::test_pool().await;
    let t = now();

    let genre = insert(
        &pool,
        &NewGenre {
            name: "Paginated".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    // Tag 5 items with the genre.
    let mut item_ids = Vec::with_capacity(5);
    for _ in 0..5 {
        let item_id = insert_test_media_item(&pool, t).await;
        tag_item(
            &pool,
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

    // Total count should be 5.
    assert_eq!(
        count_items_by_genre(&pool, genre.id.clone(), None)
            .await
            .expect("count"),
        5
    );

    // Page 1: offset 0, limit 2.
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

    // Page 2: offset 2, limit 2.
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

    // Page 3 (partial): offset 4, limit 2.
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

    // Page 4 (empty): offset 6, limit 2.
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

    // Pages are disjoint and cover exactly the 5 tagged items. Ids are UUIDs
    // now, so the ordering is arbitrary — only the pagination contract
    // (sizes, disjointness, completeness) is pinned here.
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

// -----------------------------------------------------------------------
// Cascade behaviour
// -----------------------------------------------------------------------

#[tokio::test]
async fn deleting_media_item_removes_genre_tags_but_not_genre() {
    let pool = test_support::test_pool().await;
    let t = now();

    let item_id = insert_test_media_item(&pool, t).await;
    let genre = insert(
        &pool,
        &NewGenre {
            name: "Crime".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    tag_item(
        &pool,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag item");

    // Delete the media item.
    media_item::delete(&pool, item_id)
        .await
        .expect("delete media item");

    // The genre row should still exist.
    let found = find_by_id(&pool, genre.id.clone())
        .await
        .expect("genre still exists");
    assert_eq!(found.name, "Crime", "genre row must survive item deletion");

    // The tag should be gone.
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
    let pool = test_support::test_pool().await;
    let t = now();

    let item_id = insert_test_media_item(&pool, t).await;
    let genre = insert(
        &pool,
        &NewGenre {
            name: "Fantasy".to_owned(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre");

    tag_item(
        &pool,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag item");

    // Delete the genre.
    delete(&pool, genre.id.clone()).await.expect("delete genre");

    // The genre row should be gone.
    let err = find_by_id(&pool, genre.id)
        .await
        .expect_err("genre deleted");
    assert!(matches!(&err, ModelError::GenreNotFound(_)));

    // The item should still exist (media_item not cascade-deleted).
    let item = media_item::find_by_id(&pool, item_id.clone())
        .await
        .expect("media item still exists");
    assert_eq!(item.id, item_id, "deleting a genre must not delete items");
}

// ---------------------------------------------------------------------------
// Batch operations (MAR-024 post-task efficiency)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn find_by_names_returns_existing_genres() {
    let pool = test_support::test_pool().await;
    let t = now();

    let _g1 = insert(
        &pool,
        &NewGenre {
            name: "action".into(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert action");

    let _g2 = insert(
        &pool,
        &NewGenre {
            name: "drama".into(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert drama");

    let names: Vec<String> = vec!["action".into(), "comedy".into(), "drama".into()];
    let found = find_by_names(&pool, &names).await.expect("batch lookup");

    // Only "action" and "drama" exist; "comedy" is silently omitted.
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
    let pool = test_support::test_pool().await;
    let t = now();

    let genres = vec![
        NewGenre {
            name: "sci-fi".into(),
            created_at: t,
            updated_at: t,
        },
        NewGenre {
            name: "horror".into(),
            created_at: t,
            updated_at: t,
        },
    ];

    let inserted = insert_batch(&pool, &genres).await.expect("batch insert");
    assert_eq!(inserted.len(), 2);

    // Verify both exist in DB.
    let found = find_by_names(&pool, &["sci-fi".into(), "horror".into()])
        .await
        .expect("verify");
    assert_eq!(found.len(), 2);
}

#[tokio::test]
async fn insert_batch_empty_input_returns_empty() {
    let pool = test_support::test_pool().await;
    let inserted = insert_batch(&pool, &[]).await.expect("empty batch");
    assert!(inserted.is_empty());
}

#[tokio::test]
async fn tag_items_batch_tags_multiple_genres() {
    let pool = test_support::test_pool().await;
    let t = now();

    let _lib = library::insert(
        &pool,
        &NewLibrary {
            name: "test-tag-batch".into(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let item_id = insert_test_media_item(&pool, t).await;

    // Insert genres first.
    let g1 = insert(
        &pool,
        &NewGenre {
            name: "tag-a".into(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert genre a");
    let g2 = insert(
        &pool,
        &NewGenre {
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

    tag_items_batch(&pool, &tags).await.expect("batch tag");

    let item_genres = find_genres_for_item(&pool, item_id)
        .await
        .expect("find genres");
    assert_eq!(item_genres.len(), 2);
}

#[tokio::test]
async fn tag_items_batch_empty_input_is_noop() {
    let pool = test_support::test_pool().await;
    tag_items_batch(&pool, &[]).await.expect("empty batch tag");
}

#[tokio::test]
async fn full_batch_write_cycle_clear_insert_tag() {
    // Simulate what write_genres_in_tx does: clear -> batch lookup ->
    // batch insert new -> batch tag. Proves the whole cycle is coherent.
    let pool = test_support::test_pool().await;
    let t = now();

    let item_id = insert_test_media_item(&pool, t).await;

    // Pre-populate a stale genre tag.
    let stale = insert(
        &pool,
        &NewGenre {
            name: "stale".into(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert stale");
    tag_item(
        &pool,
        &NewMediaItemGenre {
            media_item_id: item_id.clone(),
            genre_id: stale.id,
            created_at: t,
        },
    )
    .await
    .expect("tag stale");

    // Now run the batch cycle with new names.
    clear_genres_for_item(&pool, item_id.clone())
        .await
        .expect("clear");

    let names = vec!["fresh-a".to_string(), "fresh-b".to_string()];
    let existing = find_by_names(&pool, &names).await.expect("find");
    assert!(existing.is_empty(), "no genres should exist yet");

    let new_genres: Vec<NewGenre> = names
        .iter()
        .map(|n| NewGenre {
            name: n.clone(),
            created_at: t,
            updated_at: t,
        })
        .collect();
    let inserted = insert_batch(&pool, &new_genres)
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
    tag_items_batch(&pool, &tags).await.expect("batch tag");

    let item_genres = find_genres_for_item(&pool, item_id).await.expect("find");
    let result_names: Vec<&str> = item_genres.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(result_names.len(), 2);
    assert!(result_names.contains(&"fresh-a"));
    assert!(result_names.contains(&"fresh-b"));
    assert!(!result_names.contains(&"stale"));
}
