use super::*;
use crate::test_support;

#[tokio::test]
async fn insert_and_find_session_round_trips() {
    let db = test_support::test_db().await;
    let user = test_support::seed_user(&db.handle, "sessionuser", false).await;
    let t = test_support::now_secs();
    let expires = t + 3600;

    let token = uuid::Uuid::new_v4().to_string();

    let session = insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: token.clone(),
            user_id: user.id.clone(),
            created_at: t,
            expires_at: expires,
        },
    )
    .await
    .expect("insert session");

    assert_eq!(session.user_id, user.id);
    assert_eq!(session.expires_at, expires);

    let stored: String = sqlx::query_scalar("SELECT token FROM sessions WHERE id = ?1")
        .bind(session.id.to_string())
        .fetch_one(&db.pool)
        .await
        .expect("stored token hash");
    assert_ne!(stored, token, "raw token must not be stored");
    assert_eq!(
        stored,
        crate::token::TokenHash::from_raw(&token).as_str(),
        "stored value is the deterministic hash"
    );

    let found = find_by_token(&db.pool, &token)
        .await
        .expect("find_by_token")
        .expect("session should exist");
    assert_eq!(found.id, session.id);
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
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let user = test_support::seed_user(&db.handle, "expireduser", false).await;

    let token = uuid::Uuid::new_v4().to_string();

    insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: token.clone(),
            user_id: user.id,
            created_at: t - 7200,
            expires_at: t - 1,
        },
    )
    .await
    .expect("insert expired session");

    let found = find_by_token(&db.pool, &token)
        .await
        .expect("find_by_token");
    assert!(
        found.is_none(),
        "expired session should be filtered by the query"
    );
}

#[tokio::test]
async fn activate_pin_override_ties_override_to_session_expiry() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let user = test_support::seed_user(&db.handle, "pinuser", false).await;

    let token = uuid::Uuid::new_v4().to_string();
    let expires = t + 3600;
    insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: token.clone(),
            user_id: user.id,
            created_at: t,
            expires_at: expires,
        },
    )
    .await
    .expect("insert session");

    let fresh = find_by_token(&db.pool, &token).await.expect("find");
    assert_eq!(fresh.unwrap().pin_override_expires_at, None);

    let override_expiry = activate_pin_override(&db.pool, &db.handle, &token)
        .await
        .expect("activate");
    assert_eq!(override_expiry, expires);

    let session = find_by_token(&db.pool, &token).await.expect("find");
    assert_eq!(session.unwrap().pin_override_expires_at, Some(expires));
}

#[tokio::test]
async fn activate_pin_override_on_expired_session_fails() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let user = test_support::seed_user(&db.handle, "pinuserexp", false).await;

    let token = uuid::Uuid::new_v4().to_string();
    insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: token.clone(),
            user_id: user.id,
            created_at: t - 7200,
            expires_at: t - 1,
        },
    )
    .await
    .expect("insert expired session");

    let err = activate_pin_override(&db.pool, &db.handle, &token)
        .await
        .expect_err("expired session should reject the override");
    assert!(
        matches!(err, crate::models::error::ModelError::InvalidCredentials),
        "expected InvalidCredentials, got {err:?}"
    );
}

#[tokio::test]
async fn delete_session_works() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let user = test_support::seed_user(&db.handle, "deletesessionuser", false).await;

    let token = uuid::Uuid::new_v4().to_string();

    insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: token.clone(),
            user_id: user.id,
            created_at: t,
            expires_at: t + 3600,
        },
    )
    .await
    .expect("insert session");

    delete(&db.handle, &token).await.expect("delete");

    let found = find_by_token(&db.pool, &token)
        .await
        .expect("find_by_token");
    assert!(found.is_none(), "session should be gone after delete");
}

#[tokio::test]
async fn delete_nonexistent_is_idempotent() {
    let db = test_support::test_db().await;
    delete(&db.handle, "not-a-real-token")
        .await
        .expect("delete nonexistent should be idempotent");
}

#[tokio::test]
async fn delete_expired_cleans_up() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let user = test_support::seed_user(&db.handle, "cleanupuser", false).await;

    let active = uuid::Uuid::new_v4().to_string();
    insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: active.clone(),
            user_id: user.id.clone(),
            created_at: t,
            expires_at: t + 3600,
        },
    )
    .await
    .expect("insert active");

    let expired = uuid::Uuid::new_v4().to_string();
    insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: expired.clone(),
            user_id: user.id.clone(),
            created_at: t - 7200,
            expires_at: t - 1,
        },
    )
    .await
    .expect("insert expired");

    let removed = delete_expired(&db.handle).await.expect("delete_expired");
    assert_eq!(removed, 1, "should remove exactly one expired session");

    assert!(find_by_token(&db.pool, &active).await.unwrap().is_some());
    assert!(find_by_token(&db.pool, &expired).await.unwrap().is_none());
}

#[tokio::test]
async fn delete_by_user_cleans_all_sessions_for_user() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let user = test_support::seed_user(&db.handle, "multisessionuser", false).await;

    let tok1 = uuid::Uuid::new_v4().to_string();
    let tok2 = uuid::Uuid::new_v4().to_string();

    insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: tok1.clone(),
            user_id: user.id.clone(),
            created_at: t,
            expires_at: t + 3600,
        },
    )
    .await
    .expect("insert 1");

    insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: tok2.clone(),
            user_id: user.id.clone(),
            created_at: t,
            expires_at: t + 7200,
        },
    )
    .await
    .expect("insert 2");

    let removed = delete_by_user(&db.handle, user.id)
        .await
        .expect("delete_by_user");
    assert_eq!(removed, 2);

    assert!(find_by_token(&db.pool, &tok1).await.unwrap().is_none());
    assert!(find_by_token(&db.pool, &tok2).await.unwrap().is_none());
}

#[tokio::test]
async fn find_valid_with_user_joins_profile_and_pin_override() {
    let db = test_support::test_db().await;
    let user = test_support::seed_user(&db.handle, "profileduser", false).await;
    let profile = crate::models::profile::find_by_user_id(&db.pool, user.id.clone())
        .await
        .expect("seeded profile");
    let profile = crate::models::profile::update_admin(
        &db.pool,
        &db.handle,
        profile.id.clone(),
        &crate::models::profile::UpdateAdminProfile {
            display_name: "Kiddo".to_owned(),
            kind: mariner_types::ProfileKind::Kid,
            avatar_key: Some("12".to_owned()),
            max_content_rating: Some("PG".to_owned()),
        },
    )
    .await
    .expect("admin update");

    let t = test_support::now_secs();
    let token = uuid::Uuid::new_v4().to_string();
    insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: token.clone(),
            user_id: user.id.clone(),
            created_at: t,
            expires_at: t + 3600,
        },
    )
    .await
    .expect("insert session");

    let row = find_valid_with_user(&db.pool, &token)
        .await
        .expect("query")
        .expect("valid session");
    assert_eq!(row.id, user.id);
    assert_eq!(row.username, "profileduser");
    assert_eq!(row.profile_id, profile.id);
    assert_eq!(row.profile_display_name, "Kiddo");
    assert_eq!(row.profile_kind, "kid");
    assert_eq!(row.profile_avatar_key.as_deref(), Some("12"));
    assert_eq!(row.max_content_rating.as_deref(), Some("PG"));
    assert!(!row.pin_override_active, "no override before activation");

    activate_pin_override(&db.pool, &db.handle, &token)
        .await
        .expect("activate override");
    let row = find_valid_with_user(&db.pool, &token)
        .await
        .expect("query")
        .expect("valid session");
    assert!(
        row.pin_override_active,
        "the override flag must be computed in the same JOIN"
    );
}
