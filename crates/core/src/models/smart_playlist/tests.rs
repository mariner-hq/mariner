//! Repository tests for smart playlists — persistence only.
//!
//! Evaluation moved to the shared browse engine (ADR-070), so these tests
//! cover the store: insert/find/update/delete and the builder's name guard.
//! Filter semantics are covered by the browse-query compiler tests and the
//! API's evaluate tests.

use super::model::*;
use super::repo::*;
use crate::domain::{SmartPlaylistId, UserId};
use crate::models::ModelError;
use crate::test_support::{self, test_db};
use serde_json::json;

async fn seed_user(handle: &crate::write_actor::WriteActorHandle, name: &str) -> UserId {
    test_support::seed_user(handle, name, false).await.id
}

fn new_playlist(owner: &UserId, name: &str, sorts: Option<&str>) -> NewSmartPlaylist {
    NewSmartPlaylist::builder()
        .owner_user_id(owner.clone())
        .name(name.to_owned())
        .rules(json!({ "kind": "group", "conjunction": "and", "children": [] }))
        .sorts(sorts.map(str::to_owned))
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
        .rules(json!(null))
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
    assert_eq!(inserted.sorts.as_deref(), Some("rating_desc"));
    assert_eq!(inserted.rules.0["kind"], "group");

    let found = find_by_id(&db.pool, inserted.id.clone())
        .await
        .expect("find");
    assert_eq!(found, inserted);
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

    let rules = json!({ "kind": "clause", "field": "watched", "operator": "eq", "value": { "type": "bool", "value": false } });
    let updated = update(
        &db.pool,
        &db.handle,
        playlist.id.clone(),
        "After",
        &rules,
        Some("title_asc"),
        2_000,
    )
    .await
    .expect("update");

    assert_eq!(updated.name, "After");
    assert_eq!(updated.sorts.as_deref(), Some("title_asc"));
    assert_eq!(updated.rules.0, rules);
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
        &json!(null),
        None,
        1,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ModelError::SmartPlaylistNotFound(_)));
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
