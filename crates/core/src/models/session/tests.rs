use super::*;
use crate::test_support;

#[tokio::test]
async fn insert_and_find_session_round_trips() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();
    let expires = t + 3600;

    // First insert a user so the FK is valid.
    let user = crate::models::user::insert(
        &pool,
        &crate::models::NewUser {
            username: "sessionuser".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    let token = uuid::Uuid::new_v4().to_string();

    let session = insert(
        &pool,
        &NewSession {
            token: token.clone(),
            user_id: user.id.clone(),
            created_at: t,
            expires_at: expires,
        },
    )
    .await
    .expect("insert session");

    assert_eq!(session.token, token);
    assert_eq!(session.user_id, user.id);
    assert_eq!(session.expires_at, expires);

    // Verify find_by_token works.
    let found = find_by_token(&pool, &token)
        .await
        .expect("find_by_token")
        .expect("session should exist");
    assert_eq!(found.token, token);
    assert_eq!(found.user_id, user.id);
}

#[tokio::test]
async fn find_by_token_nonexistent_returns_none() {
    let pool = test_support::test_pool().await;
    let result = find_by_token(&pool, "nonexistent-token")
        .await
        .expect("find_by_token");
    assert!(result.is_none(), "nonexistent token should return None");
}

#[tokio::test]
async fn expired_session_returns_none() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let user = crate::models::user::insert(
        &pool,
        &crate::models::NewUser {
            username: "expireduser".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    let token = uuid::Uuid::new_v4().to_string();

    // Create a session that expired 1 second ago.
    insert(
        &pool,
        &NewSession {
            token: token.clone(),
            user_id: user.id,
            created_at: t - 7200,
            expires_at: t - 1,
        },
    )
    .await
    .expect("insert expired session");

    let found = find_by_token(&pool, &token).await.expect("find_by_token");
    assert!(
        found.is_none(),
        "expired session should be filtered by the query"
    );
}

#[tokio::test]
async fn activate_pin_override_ties_override_to_session_expiry() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let user = crate::models::user::insert(
        &pool,
        &crate::models::NewUser {
            username: "pinuser".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    let token = uuid::Uuid::new_v4().to_string();
    let expires = t + 3600;
    insert(
        &pool,
        &NewSession {
            token: token.clone(),
            user_id: user.id,
            created_at: t,
            expires_at: expires,
        },
    )
    .await
    .expect("insert session");

    // Fresh sessions have no override.
    let fresh = find_by_token(&pool, &token).await.expect("find");
    assert_eq!(fresh.unwrap().pin_override_expires_at, None);

    // Activating sets the override to the session's own expiry.
    let override_expiry = activate_pin_override(&pool, &token)
        .await
        .expect("activate");
    assert_eq!(override_expiry, expires);

    let session = find_by_token(&pool, &token).await.expect("find");
    assert_eq!(session.unwrap().pin_override_expires_at, Some(expires));
}

#[tokio::test]
async fn activate_pin_override_on_expired_session_fails() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let user = crate::models::user::insert(
        &pool,
        &crate::models::NewUser {
            username: "pinuserexp".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    let token = uuid::Uuid::new_v4().to_string();
    insert(
        &pool,
        &NewSession {
            token: token.clone(),
            user_id: user.id,
            created_at: t - 7200,
            expires_at: t - 1,
        },
    )
    .await
    .expect("insert expired session");

    let err = activate_pin_override(&pool, &token)
        .await
        .expect_err("expired session should reject the override");
    assert!(
        matches!(err, crate::models::error::ModelError::InvalidCredentials),
        "expected InvalidCredentials, got {err:?}"
    );
}

#[tokio::test]
async fn delete_session_works() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let user = crate::models::user::insert(
        &pool,
        &crate::models::NewUser {
            username: "deletesessionuser".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    let token = uuid::Uuid::new_v4().to_string();

    insert(
        &pool,
        &NewSession {
            token: token.clone(),
            user_id: user.id,
            created_at: t,
            expires_at: t + 3600,
        },
    )
    .await
    .expect("insert session");

    delete(&pool, &token).await.expect("delete");

    let found = find_by_token(&pool, &token).await.expect("find_by_token");
    assert!(found.is_none(), "session should be gone after delete");
}

#[tokio::test]
async fn delete_nonexistent_is_idempotent() {
    let pool = test_support::test_pool().await;
    delete(&pool, "not-a-real-token")
        .await
        .expect("delete nonexistent should be idempotent");
}

#[tokio::test]
async fn delete_expired_cleans_up() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let user = crate::models::user::insert(
        &pool,
        &crate::models::NewUser {
            username: "cleanupuser".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    // Active session.
    let active = uuid::Uuid::new_v4().to_string();
    insert(
        &pool,
        &NewSession {
            token: active.clone(),
            user_id: user.id.clone(),
            created_at: t,
            expires_at: t + 3600,
        },
    )
    .await
    .expect("insert active");

    // Expired session.
    let expired = uuid::Uuid::new_v4().to_string();
    insert(
        &pool,
        &NewSession {
            token: expired.clone(),
            user_id: user.id.clone(),
            created_at: t - 7200,
            expires_at: t - 1,
        },
    )
    .await
    .expect("insert expired");

    let removed = delete_expired(&pool).await.expect("delete_expired");
    assert_eq!(removed, 1, "should remove exactly one expired session");

    // Active should still exist.
    assert!(find_by_token(&pool, &active).await.unwrap().is_some());
    // Expired should be gone.
    assert!(find_by_token(&pool, &expired).await.unwrap().is_none());
}

#[tokio::test]
async fn delete_by_user_cleans_all_sessions_for_user() {
    let pool = test_support::test_pool().await;
    let t = test_support::now_secs();

    let user = crate::models::user::insert(
        &pool,
        &crate::models::NewUser {
            username: "multisessionuser".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    let tok1 = uuid::Uuid::new_v4().to_string();
    let tok2 = uuid::Uuid::new_v4().to_string();

    insert(
        &pool,
        &NewSession {
            token: tok1.clone(),
            user_id: user.id.clone(),
            created_at: t,
            expires_at: t + 3600,
        },
    )
    .await
    .expect("insert 1");

    insert(
        &pool,
        &NewSession {
            token: tok2.clone(),
            user_id: user.id.clone(),
            created_at: t,
            expires_at: t + 7200,
        },
    )
    .await
    .expect("insert 2");

    let removed = delete_by_user(&pool, user.id)
        .await
        .expect("delete_by_user");
    assert_eq!(removed, 2);

    assert!(find_by_token(&pool, &tok1).await.unwrap().is_none());
    assert!(find_by_token(&pool, &tok2).await.unwrap().is_none());
}
