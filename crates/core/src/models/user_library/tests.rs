use super::*;
use crate::domain::LibraryId;
use crate::models::library::{self, LibraryType, NewLibrary};
use crate::test_support;

async fn setup(pool: &sqlx::SqlitePool) -> (crate::domain::UserId, LibraryId, LibraryId) {
    let t = test_support::now_secs();

    let user = crate::models::user::insert(
        pool,
        &crate::models::NewUser {
            username: "libuser".to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$salt$hash".to_owned(),
            display_name: None,
            is_admin: false,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert user");

    let lib1 = library::insert(
        pool,
        &NewLibrary {
            name: "Movies".to_owned(),
            r#type: LibraryType::Movie,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library 1");

    let lib2 = library::insert(
        pool,
        &NewLibrary {
            name: "TV".to_owned(),
            r#type: LibraryType::Tv,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert library 2");

    (user.id, lib1.id, lib2.id)
}

#[tokio::test]
async fn grant_and_find_round_trips() {
    let pool = test_support::test_pool().await;
    let (user_id, lib1_id, lib2_id) = setup(&pool).await;

    grant(&pool, user_id.clone(), lib1_id.clone())
        .await
        .expect("grant lib1");
    grant(&pool, user_id.clone(), lib2_id.clone())
        .await
        .expect("grant lib2");

    let libs = find_for_user(&pool, user_id.clone())
        .await
        .expect("find_for_user");
    assert_eq!(libs.len(), 2);
    assert!(libs.contains(&lib1_id));
    assert!(libs.contains(&lib2_id));
}

#[tokio::test]
async fn grant_is_idempotent() {
    let pool = test_support::test_pool().await;
    let (user_id, lib1_id, _) = setup(&pool).await;

    grant(&pool, user_id.clone(), lib1_id.clone())
        .await
        .expect("first grant");
    grant(&pool, user_id.clone(), lib1_id.clone())
        .await
        .expect("second grant should be idempotent");

    let libs = find_for_user(&pool, user_id.clone())
        .await
        .expect("find_for_user");
    assert_eq!(
        libs.len(),
        1,
        "duplicate grant should not create extra rows"
    );
}

#[tokio::test]
async fn revoke_removes_access() {
    let pool = test_support::test_pool().await;
    let (user_id, lib1_id, lib2_id) = setup(&pool).await;

    grant(&pool, user_id.clone(), lib1_id.clone())
        .await
        .expect("grant 1");
    grant(&pool, user_id.clone(), lib2_id.clone())
        .await
        .expect("grant 2");

    revoke(&pool, user_id.clone(), lib1_id.clone())
        .await
        .expect("revoke");

    let libs = find_for_user(&pool, user_id.clone())
        .await
        .expect("find_for_user");
    assert_eq!(libs.len(), 1);
    assert_eq!(libs[0], lib2_id);
}

#[tokio::test]
async fn set_libraries_replaces_entire_list() {
    let pool = test_support::test_pool().await;
    let (user_id, lib1_id, lib2_id) = setup(&pool).await;

    // Start with one library.
    grant(&pool, user_id.clone(), lib1_id.clone())
        .await
        .expect("grant");

    // Replace with only lib2.
    set_libraries(&pool, user_id.clone(), std::slice::from_ref(&lib2_id))
        .await
        .expect("set_libraries");

    let libs = find_for_user(&pool, user_id.clone())
        .await
        .expect("find_for_user");
    assert_eq!(libs, vec![lib2_id]);
}

#[tokio::test]
async fn new_user_sees_zero_libraries() {
    let pool = test_support::test_pool().await;
    let (user_id, _, _) = setup(&pool).await;

    let libs = find_for_user(&pool, user_id).await.expect("find_for_user");
    assert!(
        libs.is_empty(),
        "new non-admin user should see zero libraries by default"
    );
}

#[tokio::test]
async fn delete_by_user_cleans_all_grants() {
    let pool = test_support::test_pool().await;
    let (user_id, lib1_id, lib2_id) = setup(&pool).await;

    grant(&pool, user_id.clone(), lib1_id.clone())
        .await
        .expect("grant 1");
    grant(&pool, user_id.clone(), lib2_id.clone())
        .await
        .expect("grant 2");

    delete_by_user(&pool, user_id.clone())
        .await
        .expect("delete_by_user");

    let libs = find_for_user(&pool, user_id.clone())
        .await
        .expect("find_for_user");
    assert!(libs.is_empty());
}
