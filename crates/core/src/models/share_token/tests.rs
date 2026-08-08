use super::*;
use crate::domain::{ItemId, LibraryId};
use crate::models::error::ModelError;
use crate::models::library::{self, LibraryType, NewLibrary};
use crate::models::media_item::{self, NewMediaItem};
use crate::models::user::{self, NewUser};
use crate::test_support;

/// Seed an admin user, a library, and an item. Returns their ids.
async fn setup(pool: &sqlx::SqlitePool) -> (crate::domain::UserId, LibraryId, ItemId) {
    let t = test_support::now_secs();

    let user = user::insert(
        pool,
        &NewUser {
            username: "share-admin".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: true,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert admin user");

    let lib = library::insert(
        pool,
        &NewLibrary {
            name: "Shared Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library");

    let item = media_item::insert(
        pool,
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

fn new_token(created_by: crate::domain::UserId) -> NewShareToken {
    NewShareToken {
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
    let pool = test_support::test_pool().await;
    let (user_id, lib_id, _) = setup(&pool).await;

    let mut new = new_token(user_id.clone());
    new.scope = ShareScope::Library;
    new.library_id = Some(lib_id.clone());

    let inserted = insert(&pool, &new).await.expect("insert token");
    assert_eq!(inserted.token, new.token);
    assert_eq!(inserted.scope, ShareScope::Library);
    assert_eq!(inserted.library_id, Some(lib_id));
    assert_eq!(inserted.item_id, None);
    assert_eq!(inserted.created_by, user_id);
    assert_eq!(inserted.expires_at, None);
    assert_eq!(inserted.revoked_at, None);

    let found = find_by_token(&pool, &new.token)
        .await
        .expect("find token")
        .expect("token exists");
    assert_eq!(found, inserted);
}

#[tokio::test]
async fn item_token_round_trips_with_item_scope() {
    let pool = test_support::test_pool().await;
    let (user_id, _, item_id) = setup(&pool).await;

    let mut new = new_token(user_id.clone());
    new.scope = ShareScope::Item;
    new.item_id = Some(item_id.clone());

    let inserted = insert(&pool, &new).await.expect("insert item token");
    assert_eq!(inserted.scope, ShareScope::Item);
    assert_eq!(inserted.item_id, Some(item_id));
    assert_eq!(inserted.library_id, None);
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
    let pool = test_support::test_pool().await;
    let (user_id, lib_id, _) = setup(&pool).await;

    let other_admin = user::insert(
        &pool,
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

    insert(&pool, &older).await.expect("insert older");
    insert(&pool, &newer).await.expect("insert newer");
    insert(
        &pool,
        &NewShareToken {
            token: uuid::Uuid::new_v4().to_string(),
            scope: ShareScope::Library,
            library_id: Some(lib_id),
            item_id: None,
            created_by: other_admin.id,
            created_at: test_support::now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("insert other admin's token");

    let list = list_by_creator(&pool, user_id).await.expect("list");
    assert_eq!(list.len(), 2, "only the admin's own tokens");
    assert_eq!(list[0].token, newer.token, "newest first");
    assert_eq!(list[1].token, older.token);
}

#[tokio::test]
async fn revoke_sets_revoked_at_and_is_idempotent() {
    let pool = test_support::test_pool().await;
    let (user_id, lib_id, _) = setup(&pool).await;

    let mut new = new_token(user_id);
    new.library_id = Some(lib_id);
    insert(&pool, &new).await.expect("insert token");

    revoke(&pool, &new.token).await.expect("first revoke");

    let row = find_by_token(&pool, &new.token)
        .await
        .expect("find")
        .expect("token still present after revoke");
    assert!(
        row.revoked_at.is_some(),
        "revoked token must carry a revoked_at timestamp"
    );

    // Second revoke of the same token is idempotent.
    revoke(&pool, &new.token)
        .await
        .expect("second revoke succeeds");
}

#[tokio::test]
async fn revoke_missing_token_returns_not_found() {
    let pool = test_support::test_pool().await;
    let err = revoke(&pool, "no-such-token")
        .await
        .expect_err("revoking a missing token must fail");
    assert!(
        matches!(err, ModelError::ShareTokenNotFound(_)),
        "expected ShareTokenNotFound, got {err:?}"
    );
}

#[tokio::test]
async fn schema_check_rejects_token_with_both_scope_ids() {
    let pool = test_support::test_pool().await;
    let (user_id, lib_id, item_id) = setup(&pool).await;

    // Violates the CHECK: a 'library' token with an item_id set too.
    let mut bad = new_token(user_id);
    bad.library_id = Some(lib_id);
    bad.item_id = Some(item_id);

    let err = insert(&pool, &bad).await.expect_err("CHECK must reject");
    assert!(
        matches!(err, ModelError::DatabaseError(_)),
        "expected DatabaseError from CHECK constraint, got {err:?}"
    );
}

#[tokio::test]
async fn schema_check_rejects_scope_without_matching_id() {
    let pool = test_support::test_pool().await;
    let (user_id, _, _) = setup(&pool).await;

    // Violates the CHECK: scope_type is 'library' but library_id is NULL.
    let bad = new_token(user_id);

    let err = insert(&pool, &bad).await.expect_err("CHECK must reject");
    assert!(
        matches!(err, ModelError::DatabaseError(_)),
        "expected DatabaseError from CHECK constraint, got {err:?}"
    );
}
