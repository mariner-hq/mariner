use super::*;
use crate::models::error::ModelError;
use crate::test_support;
use mariner_types::ProfileKind;

#[tokio::test]
async fn seed_user_has_a_standard_profile() {
    let db = test_support::test_db().await;
    let user = test_support::seed_user(&db.handle, "viewer", false).await;

    let profile = find_by_user_id(&db.pool, user.id.clone())
        .await
        .expect("account creation must create its profile");
    assert_eq!(profile.user_id, user.id);
    assert_eq!(profile.kind, ProfileKind::Standard);
    assert_eq!(profile.display_name, "viewer");
    assert_eq!(profile.max_content_rating, None);
}

#[tokio::test]
async fn a_second_profile_for_the_same_account_is_rejected() {
    let db = test_support::test_db().await;
    let user = test_support::seed_user(&db.handle, "viewer", false).await;

    let now = test_support::now_secs();
    let err = insert(
        &db.handle,
        &NewProfile {
            user_id: user.id.clone(),
            display_name: "Other".to_owned(),
            kind: ProfileKind::Kid,
            avatar_key: None,
            theme_id: None,
            max_content_rating: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect_err("a second profile must be rejected");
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

    let profile = find_by_user_id(&db.pool, owner.id.clone())
        .await
        .expect("profile");
    assert!(
        find_by_id_for_user(&db.pool, profile.id.clone(), owner.id)
            .await
            .is_ok()
    );

    // Same not-found error as a nonexistent id, so existence never leaks.
    let err = find_by_id_for_user(&db.pool, profile.id, other.id)
        .await
        .expect_err("foreign profile must not be readable");
    assert!(matches!(err, ModelError::ProfileNotFound(_)), "got {err:?}");
}
