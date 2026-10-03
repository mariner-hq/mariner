use crate::domain::UserId;
use crate::models::error::ModelError;

use super::*;
use crate::test_support;

fn phc_hash() -> String {
    // PHC-format placeholder hash — real Argon2id hashing is not exercised here.
    "$argon2id$v=19$m=65536,t=3,p=4$c29tZXNhbHQ$c29tZWhhc2g".to_owned()
}

#[tokio::test]
async fn insert_user_round_trips_correctly() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let user = insert(
        &db.handle,
        &NewUser {
            username: "alice".to_owned(),
            password_hash: phc_hash(),
            display_name: Some("Alice Smith".to_owned()),
            is_admin: true,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    assert_eq!(user.username, "alice");
    assert_eq!(
        user.password_hash,
        phc_hash(),
        "password_hash should round-trip as opaque string"
    );
    assert_eq!(user.display_name, Some("Alice Smith".to_owned()));
    assert!(user.is_admin, "is_admin should be true");
    assert_eq!(user.created_at, t);
    assert_eq!(user.updated_at, t);

    let found = find_by_username(&db.pool, "alice")
        .await
        .expect("find_by_username");
    assert_eq!(found.id, user.id);

    let found_by_id = find_by_id(&db.pool, user.id).await.expect("find_by_id");
    assert_eq!(found_by_id.username, "alice");
}

#[tokio::test]
async fn duplicate_username_rejected() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    insert(
        &db.handle,
        &NewUser {
            username: "bob".to_owned(),
            password_hash: phc_hash(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("first insert should succeed");

    // Attempt to insert a second user with the same username.
    let err = insert(
        &db.handle,
        &NewUser {
            username: "bob".to_owned(),
            password_hash: phc_hash(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect_err("duplicate username should fail");

    assert!(
        matches!(&err, ModelError::DuplicateUser(name) if name == "bob"),
        "expected DuplicateUser, got {err:?}",
    );
}

#[tokio::test]
async fn find_by_username_nonexistent_returns_not_found() {
    let pool = test_support::test_pool().await;

    let err = find_by_username(&pool, "nobody")
        .await
        .expect_err("expected UserNotFound");

    assert_eq!(err, ModelError::UserNotFound("nobody".to_owned()));
}

#[tokio::test]
async fn find_by_id_nonexistent_returns_not_found() {
    let pool = test_support::test_pool().await;
    let missing = UserId::new();

    let err = find_by_id(&pool, missing.clone())
        .await
        .expect_err("expected UserNotFound");

    assert_eq!(err, ModelError::UserNotFound(missing.to_string()));
}

#[tokio::test]
async fn update_with_profile_writes_account_and_profile_atomically() {
    let db = test_support::test_db().await;
    let user = test_support::seed_user(&db.handle, "carol", false).await;
    let profile = crate::models::profile::find_by_user_id(&db.pool, user.id.clone())
        .await
        .expect("seeded profile");

    // Wait a full second so the seconds-precision updated_at advances.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    update_with_profile(
        &db.handle,
        &UpdateUserWithProfile {
            user_id: user.id.clone(),
            display_name: Some("Carol Davies".to_owned()),
            is_admin: true,
            pin_hash: None,
            profile_id: profile.id.clone(),
            profile_display_name: "Carol Davies".to_owned(),
            profile_kind: crate::profile::ProfileKind::Kid,
            profile_avatar_key: Some("12".to_owned()),
            profile_max_content_rating: Some("PG".to_owned()),
        },
    )
    .await
    .expect("update should succeed");

    let updated = find_by_id(&db.pool, user.id.clone())
        .await
        .expect("user still exists");
    assert_eq!(updated.display_name, Some("Carol Davies".to_owned()));
    assert!(updated.is_admin);
    assert!(updated.updated_at > user.updated_at);
    assert_eq!(updated.created_at, user.created_at);

    let updated_profile = crate::models::profile::find_by_id(&db.pool, profile.id)
        .await
        .expect("profile still exists");
    assert_eq!(updated_profile.kind, crate::profile::ProfileKind::Kid);
    assert_eq!(updated_profile.avatar_key.as_deref(), Some("12"));
    assert_eq!(updated_profile.max_content_rating.as_deref(), Some("PG"));
}

#[tokio::test]
async fn delete_happy_path() {
    let db = test_support::test_db().await;

    let user = test_support::seed_user(&db.handle, "dave", false).await;

    delete(&db.handle, user.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&db.pool, user.id.clone())
        .await
        .expect_err("user should not exist after delete");

    assert_eq!(err, ModelError::UserNotFound(user.id.to_string()));
}

#[tokio::test]
async fn delete_nonexistent_is_idempotent() {
    let db = test_support::test_db().await;

    // Deleting a non-existent id should return Ok(()).
    let result = delete(&db.handle, UserId::new()).await;
    assert!(
        result.is_ok(),
        "deleting a non-existent user should be idempotent"
    );
}
