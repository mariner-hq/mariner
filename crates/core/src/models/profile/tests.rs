use super::*;
use crate::models::error::ModelError;
use crate::profile::ProfileKind;
use crate::test_support;

fn new_profile(user_id: crate::domain::UserId) -> NewProfile {
    let now = test_support::now_secs();
    NewProfile {
        user_id,
        display_name: "Viewer".to_owned(),
        kind: ProfileKind::Standard,
        avatar_key: None,
        max_content_rating: None,
        created_at: now,
        updated_at: now,
    }
}

#[tokio::test]
async fn insert_then_find_by_user_round_trips() {
    let db = test_support::test_db().await;
    let user = test_support::seed_user(&db.handle, "viewer", false).await;

    let created = insert(&db.handle, &new_profile(user.id.clone()))
        .await
        .expect("insert profile");
    assert_eq!(created.kind, ProfileKind::Standard);
    assert_eq!(created.display_name, "Viewer");

    let found = find_by_user_id(&db.pool, user.id.clone())
        .await
        .expect("find by user");
    assert_eq!(found, created);
}

#[tokio::test]
async fn a_second_profile_for_the_same_account_is_rejected() {
    let db = test_support::test_db().await;
    let user = test_support::seed_user(&db.handle, "viewer", false).await;

    insert(&db.handle, &new_profile(user.id.clone()))
        .await
        .expect("first profile");
    let err = insert(&db.handle, &new_profile(user.id.clone()))
        .await
        .expect_err("second profile must be rejected");
    assert!(
        matches!(err, ModelError::DuplicateProfile(_)),
        "got {err:?}"
    );
}

#[tokio::test]
async fn find_by_id_for_user_hides_foreign_profiles() {
    let db = test_support::test_db().await;
    let owner = test_support::seed_user(&db.handle, "owner", false).await;
    let other = test_support::seed_user(&db.handle, "other", false).await;

    let profile = insert(&db.handle, &new_profile(owner.id.clone()))
        .await
        .expect("profile");

    // The owner sees it; another account does not — and gets the same
    // not-found error as a nonexistent id.
    assert!(find_by_id_for_user(&db.pool, profile.id.clone(), owner.id)
        .await
        .is_ok());
    let err = find_by_id_for_user(&db.pool, profile.id, other.id)
        .await
        .expect_err("foreign profile must not be readable");
    assert!(matches!(err, ModelError::ProfileNotFound(_)), "got {err:?}");
}
