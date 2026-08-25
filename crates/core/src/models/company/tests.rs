use crate::domain::{CompanyId, ItemId};
use crate::models::error::ModelError;
use crate::models::media_item::{self, NewMediaItem};
use crate::models::LibraryType;
use crate::test_support;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

fn now() -> i64 {
    test_support::now_secs()
}

static NEXT_ITEM_ID: AtomicU64 = AtomicU64::new(0);

/// Helper: insert a media item in a temporary library and return its id.
/// Actor-backed (via `media_item::insert`) so no raw SQL is needed.
async fn insert_test_media_item(handle: &crate::write_actor::WriteActorHandle, t: i64) -> ItemId {
    let lib = test_support::seed_library(
        handle,
        &format!(
            "test_lib_company_{}_{}",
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
async fn find_all_lists_companies_ordered_by_name() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    test_support::seed_company(&db.handle, "Zeta Films").await;
    test_support::seed_company(&db.handle, "Alpha Studios").await;

    let all = find_all(&pool).await.expect("find_all");
    let names: Vec<&str> = all.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["Alpha Studios", "Zeta Films"]);
}

#[tokio::test]
async fn find_by_id_round_trips_a_company() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    let company = test_support::seed_company(&db.handle, "Paramount Pictures").await;

    let found = find_by_id(&pool, company.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, company.id);
    assert_eq!(found.name, "Paramount Pictures");
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    let err = find_by_id(&pool, CompanyId::new())
        .await
        .expect_err("must be not-found");
    assert!(matches!(err, ModelError::CompanyNotFound(_)));
}

#[tokio::test]
async fn find_companies_for_item_round_trips_after_tagging() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;
    let company = test_support::seed_company(&db.handle, "Warner Bros.").await;
    test_support::seed_media_item_company(&db.handle, &item_id, &company.id).await;

    let found = find_companies_for_item(&pool, item_id.clone())
        .await
        .expect("find_companies_for_item");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, company.id);
    assert_eq!(found[0].name, "Warner Bros.");
}

#[tokio::test]
async fn find_companies_for_item_returns_empty_when_no_tags() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;

    let found = find_companies_for_item(&pool, item_id)
        .await
        .expect("find_companies_for_item");
    assert!(found.is_empty());
}

#[tokio::test]
async fn find_companies_for_items_batch_groups_by_item() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_a = insert_test_media_item(&db.handle, t).await;
    let item_b = insert_test_media_item(&db.handle, t).await;
    let c1 = test_support::seed_company(&db.handle, "Sony Pictures").await;
    let c2 = test_support::seed_company(&db.handle, "Universal Pictures").await;

    test_support::seed_media_item_company(&db.handle, &item_a, &c1.id).await;
    test_support::seed_media_item_company(&db.handle, &item_a, &c2.id).await;
    test_support::seed_media_item_company(&db.handle, &item_b, &c2.id).await;

    let map = find_companies_for_items_batch(&pool, &[item_a.clone(), item_b.clone()])
        .await
        .expect("find_companies_for_items_batch");

    let mut names_a: Vec<&str> = map[&item_a].iter().map(|c| c.name.as_str()).collect();
    names_a.sort_unstable();
    assert_eq!(names_a, vec!["Sony Pictures", "Universal Pictures"]);

    let names_b: Vec<&str> = map[&item_b].iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names_b, vec!["Universal Pictures"]);
}

#[tokio::test]
async fn delete_company_succeeds() {
    let db = test_support::test_db().await;

    let company = test_support::seed_company(&db.handle, "Metro-Goldwyn-Mayer").await;

    delete(&db.handle, company.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&db.pool, company.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::CompanyNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_company_is_noop() {
    let db = test_support::test_db().await;
    delete(&db.handle, CompanyId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_company_cascades_tags_and_provider_ids() {
    use crate::models::provider_id::{NewProviderId, ProviderIdEntity};

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let item_id = insert_test_media_item(&db.handle, t).await;
    let company = test_support::seed_company(&db.handle, "Paramount Pictures").await;
    test_support::seed_media_item_company(&db.handle, &item_id, &company.id).await;

    // Record the company in the polymorphic provider_ids registry — the
    // delete-enforcement invariant (ADR-067) says the row must go too.
    crate::models::provider_id::upsert_many(
        &db.handle,
        &[NewProviderId {
            entity_type: ProviderIdEntity::Company,
            entity_id: company.id.to_string(),
            provider: "tmdb".to_owned(),
            provider_key: "1344".to_owned(),
        }],
    )
    .await
    .expect("record provider id");

    delete(&db.handle, company.id.clone())
        .await
        .expect("delete company");

    let err = find_by_id(&pool, company.id.clone())
        .await
        .expect_err("company should be gone");
    assert!(matches!(&err, ModelError::CompanyNotFound(_)));

    // Join rows cascade (ON DELETE CASCADE); registry rows are cleaned up
    // explicitly by `delete_for_entity`.
    let tags: Vec<(String,)> =
        sqlx::query_as("SELECT company_id FROM media_item_companies WHERE media_item_id = ?1")
            .bind(item_id.to_string())
            .fetch_all(&pool)
            .await
            .expect("read tags");
    assert!(tags.is_empty(), "company tags must cascade-delete");

    let ids = crate::models::provider_id::find_ids_for_entity(
        &pool,
        ProviderIdEntity::Company,
        &company.id.to_string(),
    )
    .await
    .expect("read provider ids");
    assert!(ids.is_empty(), "provider-id rows must be removed on delete");
}
