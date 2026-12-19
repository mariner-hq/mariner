use super::*;
use crate::models::error::ModelError;
use crate::models::library::LibraryType;
use crate::models::media_item::{self, NewMediaItem};
use crate::models::user::{self, NewUser};
use crate::test_support;
use crate::write_actor::WriteActorHandle;
use crate::{ItemId, LibraryId};

/// Seed an admin user, a library, and an item. Returns their ids.
async fn setup(handle: &WriteActorHandle) -> (crate::UserId, LibraryId, ItemId) {
    let t = test_support::now_secs();

    let user = test_support::seed_user(handle, "share-admin", true).await;

    let lib = test_support::seed_library(handle, "Shared Movies", LibraryType::Movie, "").await;

    let item = media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/media/shared.mp4".to_owned())
            .size(1024)
            .mtime(t)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert item");

    (user.id, lib.id, item.id)
}

fn new_token(created_by: crate::UserId) -> NewShareToken {
    NewShareToken {
        id: crate::ShareTokenId::new(),
        token: uuid::Uuid::new_v4().to_string(),
        scope: ShareScope::Library,
        library_id: None,
        item_id: None,
        created_by,
        created_at: test_support::now_secs(),
        expires_at: None,
    }
}

#[tokio::test]
async fn insert_and_find_round_trips() {
    let db = test_support::test_db().await;
    let (user_id, lib_id, _) = setup(&db.handle).await;
    let pool = &db.pool;

    let mut new = new_token(user_id.clone());
    new.scope = ShareScope::Library;
    new.library_id = Some(lib_id.clone());

    let inserted = insert(&db.handle, &new).await.expect("insert token");
    assert_eq!(inserted.id, new.id);
    let stored: String = sqlx::query_scalar("SELECT token FROM share_tokens WHERE id = ?1")
        .bind(inserted.id.to_string())
        .fetch_one(pool)
        .await
        .expect("stored share token");
    assert_ne!(stored, new.token, "raw share token must not be stored");
    assert_eq!(
        stored,
        crate::token::TokenHash::from_raw(&new.token).as_str()
    );
    assert_eq!(inserted.scope, ShareScope::Library);
    assert_eq!(inserted.library_id, Some(lib_id));
    assert_eq!(inserted.item_id, None);
    assert_eq!(inserted.created_by, user_id);
    assert_eq!(inserted.expires_at, None);
    assert_eq!(inserted.revoked_at, None);

    let found = find_by_token(pool, &new.token)
        .await
        .expect("find token")
        .expect("token exists");
    assert_eq!(found, inserted);
}

#[tokio::test]
async fn item_token_round_trips_with_item_scope() {
    let db = test_support::test_db().await;
    let (user_id, _, item_id) = setup(&db.handle).await;

    let mut new = new_token(user_id.clone());
    new.scope = ShareScope::Item;
    new.item_id = Some(item_id.clone());

    let inserted = insert(&db.handle, &new).await.expect("insert item token");
    assert_eq!(inserted.scope, ShareScope::Item);
    assert_eq!(inserted.item_id, Some(item_id));
    assert_eq!(inserted.library_id, None);
}

#[tokio::test]
async fn server_token_round_trips_with_neither_scope_id() {
    let db = test_support::test_db().await;
    let (user_id, _, _) = setup(&db.handle).await;

    let mut new = new_token(user_id.clone());
    new.scope = ShareScope::Server;
    new.library_id = None;
    new.item_id = None;

    let inserted = insert(&db.handle, &new).await.expect("insert server token");
    assert_eq!(inserted.scope, ShareScope::Server);
    assert_eq!(inserted.library_id, None);
    assert_eq!(inserted.item_id, None);
    let found = find_by_token(&db.pool, &new.token)
        .await
        .expect("lookup should not error")
        .expect("server token present");
    assert_eq!(found.scope, ShareScope::Server);
}

#[tokio::test]
async fn find_missing_token_returns_none() {
    let pool = test_support::test_pool().await;
    let found = find_by_token(&pool, "no-such-token")
        .await
        .expect("lookup should not error");
    assert!(found.is_none());
}

#[tokio::test]
async fn list_by_creator_returns_only_own_tokens_newest_first() {
    let db = test_support::test_db().await;
    let (user_id, lib_id, _) = setup(&db.handle).await;
    let pool = &db.pool;

    let other_admin = user::insert(
        &db.handle,
        &NewUser {
            username: "other-admin".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: true,
            created_at: 1,
            updated_at: 1,
        },
    )
    .await
    .expect("insert other admin");

    // Two tokens for our admin — the second created later.
    let mut older = new_token(user_id.clone());
    older.library_id = Some(lib_id.clone());
    older.created_at -= 100;
    let mut newer = new_token(user_id.clone());
    newer.library_id = Some(lib_id.clone());

    insert(&db.handle, &older).await.expect("insert older");
    insert(&db.handle, &newer).await.expect("insert newer");
    test_support::seed_share_token_library(&db.handle, &lib_id, &other_admin.id).await;

    let list = list_by_creator(pool, user_id).await.expect("list");
    assert_eq!(list.len(), 2, "only the admin's own tokens");
    assert_eq!(list[0].id, newer.id, "newest first");
    assert_eq!(list[1].id, older.id);
}

#[tokio::test]
async fn revoke_sets_revoked_at_and_is_idempotent() {
    let db = test_support::test_db().await;
    let (user_id, lib_id, _) = setup(&db.handle).await;
    let pool = &db.pool;

    let mut new = new_token(user_id);
    new.library_id = Some(lib_id);
    insert(&db.handle, &new).await.expect("insert token");

    revoke(pool, &db.handle, &new.id)
        .await
        .expect("first revoke");

    let row = find_by_token(pool, &new.token)
        .await
        .expect("find")
        .expect("token still present after revoke");
    assert!(
        row.revoked_at.is_some(),
        "revoked token must carry a revoked_at timestamp"
    );

    // Second revoke of the same token is idempotent.
    revoke(pool, &db.handle, &new.id)
        .await
        .expect("second revoke succeeds");
}

#[tokio::test]
async fn revoke_missing_token_returns_not_found() {
    let db = test_support::test_db().await;
    let missing = crate::ShareTokenId::new();
    let err = revoke(&db.pool, &db.handle, &missing)
        .await
        .expect_err("revoking a missing token must fail");
    assert!(
        matches!(err, ModelError::ShareTokenNotFound(_)),
        "expected ShareTokenNotFound, got {err:?}"
    );
}

#[tokio::test]
async fn schema_check_rejects_token_with_both_scope_ids() {
    let db = test_support::test_db().await;
    let (user_id, lib_id, item_id) = setup(&db.handle).await;

    // Violates the CHECK: a 'library' token with an item_id set too.
    let mut bad = new_token(user_id);
    bad.library_id = Some(lib_id);
    bad.item_id = Some(item_id);

    let err = insert(&db.handle, &bad)
        .await
        .expect_err("CHECK must reject");
    assert!(
        matches!(err, ModelError::DatabaseError(_)),
        "expected DatabaseError from CHECK constraint, got {err:?}"
    );
}

#[tokio::test]
async fn schema_check_rejects_scope_without_matching_id() {
    let db = test_support::test_db().await;
    let (user_id, _, _) = setup(&db.handle).await;

    // Violates the CHECK: scope_type is 'library' but library_id is NULL.
    let bad = new_token(user_id);

    let err = insert(&db.handle, &bad)
        .await
        .expect_err("CHECK must reject");
    assert!(
        matches!(err, ModelError::DatabaseError(_)),
        "expected DatabaseError from CHECK constraint, got {err:?}"
    );
}
