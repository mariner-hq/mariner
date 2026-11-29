//! Repository tests for smart playlists — persistence only.
//!
//! Evaluation moved to the shared browse engine, so these tests cover the
//! store: typed insert/find/update/delete, the builder's name guard, and the
//! clean-error path for a stored value that no longer decodes. Filter
//! semantics are covered by the browse-query compiler tests and the API's
//! evaluate tests.

use super::model::*;
use super::repo::*;
use crate::models::browse_query::{
    Conjunction, FilterField, FilterNode, FilterOperator, FilterValue, SortKeys,
};
use crate::models::ModelError;
use crate::test_support::{self, test_db, TestDb};
use crate::write_actor::{SqlValue, TableName, WriteCommand};
use crate::{SmartPlaylistId, UserId};
use tokio::sync::oneshot;

async fn seed_user(handle: &crate::write_actor::WriteActorHandle, name: &str) -> UserId {
    test_support::seed_user(handle, name, false).await.id
}

/// Overwrite one stored column with a value no write path would produce, to
/// exercise the decode-failure path. Still goes through the write actor.
async fn corrupt_column(db: &TestDb, id: &SmartPlaylistId, column: &'static str, value: &str) {
    let (tx, rx) = oneshot::channel();
    db.handle
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::SmartPlaylists,
            set_columns: vec![column],
            set_values: vec![SqlValue::text(value)],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .expect("send corruption update");
    rx.await.expect("corruption update reply").expect("update");
}

/// A clause filter exercising the typed vocabulary end to end.
fn rating_filter() -> FilterNode {
    FilterNode::clause(
        FilterField::Rating,
        FilterOperator::Gte,
        FilterValue::Number(7),
    )
}

fn sort_keys(tokens: &str) -> SortKeys {
    SortKeys::parse(tokens).expect("test sort tokens are valid")
}

fn new_playlist(owner: &UserId, name: &str, sorts: Option<&str>) -> NewSmartPlaylist {
    NewSmartPlaylist::builder()
        .owner_user_id(owner.clone())
        .name(name.to_owned())
        .rules(Some(FilterNode::Group {
            conjunction: Conjunction::And,
            children: vec![rating_filter()],
        }))
        .sorts(sorts.map(sort_keys))
        .created_at(1_000)
        .updated_at(1_000)
        .build()
        .expect("valid playlist")
}

#[tokio::test]
async fn builder_rejects_an_empty_name() {
    let err = NewSmartPlaylist::builder()
        .owner_user_id(UserId::new())
        .name("   ")
        .rules(None)
        .created_at(1)
        .updated_at(1)
        .build()
        .unwrap_err();
    assert!(matches!(err, ModelError::InvalidModel(_)));
}

#[tokio::test]
async fn insert_and_find_round_trips_rules_and_sorts() {
    let db = test_db().await;
    let owner = seed_user(&db.handle, "owner").await;

    let inserted = insert(
        &db.handle,
        &new_playlist(&owner, "Starring Keanu", Some("rating_desc")),
    )
    .await
    .expect("insert");
    assert_eq!(inserted.name, "Starring Keanu");
    assert_eq!(
        inserted.sorts.as_ref().map(ToString::to_string).as_deref(),
        Some("rating_desc")
    );
    assert_eq!(
        inserted.rules.0,
        Some(FilterNode::Group {
            conjunction: Conjunction::And,
            children: vec![rating_filter()],
        })
    );

    let found = find_by_id(&db.pool, inserted.id.clone())
        .await
        .expect("find");
    assert_eq!(found, inserted);
}

#[tokio::test]
async fn null_rules_decode_as_no_filter() {
    let db = test_db().await;
    let owner = seed_user(&db.handle, "owner").await;
    let playlist = NewSmartPlaylist::builder()
        .owner_user_id(owner.clone())
        .name("Everything")
        .rules(None)
        .sorts(None)
        .created_at(1_000)
        .updated_at(1_000)
        .build()
        .expect("valid playlist");

    let inserted = insert(&db.handle, &playlist).await.expect("insert");
    assert_eq!(inserted.rules.0, None);
    assert_eq!(inserted.sorts, None);

    let found = find_by_id(&db.pool, inserted.id).await.expect("find");
    assert_eq!(found.rules.0, None);
    assert_eq!(found.sorts, None);
}

#[tokio::test]
async fn find_by_owner_id_returns_only_that_owners_playlists() {
    let db = test_db().await;
    let alice = seed_user(&db.handle, "alice").await;
    let bob = seed_user(&db.handle, "bob").await;

    insert(&db.handle, &new_playlist(&alice, "Alice One", None))
        .await
        .expect("alice one");
    insert(&db.handle, &new_playlist(&alice, "Alice Two", None))
        .await
        .expect("alice two");
    insert(&db.handle, &new_playlist(&bob, "Bob One", None))
        .await
        .expect("bob one");

    let alice_playlists = find_by_owner_id(&db.pool, alice).await.expect("list");
    assert_eq!(alice_playlists.len(), 2);
    assert!(alice_playlists.iter().all(|p| p.name.starts_with("Alice")));

    let bob_playlists = find_by_owner_id(&db.pool, bob).await.expect("list");
    assert_eq!(bob_playlists.len(), 1);
    assert_eq!(bob_playlists[0].name, "Bob One");
}

#[tokio::test]
async fn update_replaces_name_rules_and_sorts_in_place() {
    let db = test_db().await;
    let owner = seed_user(&db.handle, "owner").await;
    let playlist = insert(
        &db.handle,
        &new_playlist(&owner, "Before", Some("added_desc")),
    )
    .await
    .expect("insert");

    let rules = FilterNode::clause(
        FilterField::Watched,
        FilterOperator::Eq,
        FilterValue::Bool(false),
    );
    let new_sorts = sort_keys("title_asc");
    let updated = update(
        &db.pool,
        &db.handle,
        playlist.id.clone(),
        "After",
        Some(&rules),
        Some(&new_sorts),
        2_000,
    )
    .await
    .expect("update");

    assert_eq!(updated.name, "After");
    assert_eq!(updated.sorts, Some(new_sorts));
    assert_eq!(updated.rules.0, Some(rules));
    assert_eq!(updated.updated_at, 2_000);
    assert_eq!(updated.created_at, playlist.created_at);
}

#[tokio::test]
async fn update_reports_missing_playlist() {
    let db = test_db().await;
    let err = update(
        &db.pool,
        &db.handle,
        SmartPlaylistId::new(),
        "Nope",
        None,
        None,
        1,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ModelError::SmartPlaylistNotFound(_)));
}

#[tokio::test]
async fn invalid_stored_sorts_is_a_clean_error() {
    let db = test_db().await;
    let owner = seed_user(&db.handle, "owner").await;
    let playlist = insert(&db.handle, &new_playlist(&owner, "Broken sort", None))
        .await
        .expect("insert");

    corrupt_column(&db, &playlist.id, "sorts", "nonsense_desc").await;

    let err = find_by_id(&db.pool, playlist.id).await.unwrap_err();
    assert!(
        matches!(err, ModelError::DatabaseError(ref message) if message.contains("sort keys")),
        "expected a clean decode error, got {err:?}"
    );
}

#[tokio::test]
async fn invalid_stored_rules_is_a_clean_error() {
    let db = test_db().await;
    let owner = seed_user(&db.handle, "owner").await;
    let playlist = insert(&db.handle, &new_playlist(&owner, "Broken rules", None))
        .await
        .expect("insert");

    // Valid JSON (the schema's json_valid guard passes) but not a FilterNode.
    corrupt_column(&db, &playlist.id, "rules", r#"{"kind":"sideways"}"#).await;

    let err = find_by_id(&db.pool, playlist.id).await.unwrap_err();
    assert!(
        matches!(err, ModelError::DatabaseError(_)),
        "expected a clean decode error, got {err:?}"
    );
}

#[tokio::test]
async fn delete_removes_the_playlist_and_is_not_idempotent() {
    let db = test_db().await;
    let owner = seed_user(&db.handle, "owner").await;
    let playlist = insert(&db.handle, &new_playlist(&owner, "Doomed", None))
        .await
        .expect("insert");

    delete(&db.handle, playlist.id.clone())
        .await
        .expect("delete");
    let err = find_by_id(&db.pool, playlist.id.clone()).await.unwrap_err();
    assert!(matches!(err, ModelError::SmartPlaylistNotFound(_)));

    let err = delete(&db.handle, playlist.id).await.unwrap_err();
    assert!(matches!(err, ModelError::SmartPlaylistNotFound(_)));
}
