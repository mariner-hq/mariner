use super::*;
use crate::models::session;
use crate::test_support::{now_secs, seed_session, seed_user, test_db};
use crate::{DeviceId, UserId};

fn new_device(user_id: &UserId, token: &str) -> NewDevice {
    let now = now_secs();
    NewDevice {
        id: DeviceId::new(),
        user_id: user_id.clone(),
        token: token.to_owned(),
        kind: "web".to_owned(),
        label: Some("Chrome on macOS".to_owned()),
        platform: Some("macOS".to_owned()),
        browser: Some("Chrome".to_owned()),
        model: None,
        first_seen_at: now,
        last_seen_at: now,
    }
}

#[tokio::test]
async fn insert_and_find_round_trip_scoped_to_user() {
    let db = test_db().await;
    let alice = seed_user(&db.handle, "alice", false).await;
    let bob = seed_user(&db.handle, "bob", false).await;

    let device = insert(&db.handle, &new_device(&alice.id, "token-a"))
        .await
        .expect("insert");
    assert_eq!(device.label.as_deref(), Some("Chrome on macOS"));

    let stored: String = sqlx::query_scalar("SELECT token FROM devices WHERE id = ?1")
        .bind(device.id.to_string())
        .fetch_one(&db.pool)
        .await
        .expect("stored device token");
    assert_ne!(stored, "token-a", "raw device token must not be stored");
    assert_eq!(
        stored,
        crate::token::TokenHash::from_raw("token-a").as_str()
    );

    // Scoped by user: bob cannot resolve alice's token.
    assert!(
        find_by_token_for_user(&db.pool, &alice.id, "token-a")
            .await
            .expect("query")
            .is_some()
    );
    assert!(
        find_by_token_for_user(&db.pool, &bob.id, "token-a")
            .await
            .expect("query")
            .is_none()
    );
}

#[tokio::test]
async fn revoke_kills_sessions_and_removes_the_device() {
    let db = test_db().await;
    let user = seed_user(&db.handle, "viewer", false).await;
    let device = insert(&db.handle, &new_device(&user.id, "token-1"))
        .await
        .expect("insert");

    let session = seed_session(&db.handle, &user.id).await;
    session::set_device(&db.handle, &session.id, &device.id)
        .await
        .expect("link");

    let devices = list_for_user(&db.pool, &user.id).await.expect("list");
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].session_count, 1);
    assert_eq!(devices[0].active_session_count, 1);

    let revoked = revoke(&db.handle, &device.id).await.expect("revoke");
    assert_eq!(revoked, 1);
    // No zero-session entry survives.
    assert!(
        session::find_by_id(&db.pool, session.id.clone())
            .await
            .expect("find")
            .is_none()
    );
    assert!(
        list_for_user(&db.pool, &user.id)
            .await
            .expect("list 2")
            .is_empty()
    );
}

#[tokio::test]
async fn revoke_removes_the_whole_merged_group() {
    let db = test_db().await;
    let user = seed_user(&db.handle, "viewer", false).await;
    let a = insert(&db.handle, &new_device(&user.id, "ta"))
        .await
        .expect("a");
    let b = insert(&db.handle, &new_device(&user.id, "tb"))
        .await
        .expect("b");
    let c = insert(&db.handle, &new_device(&user.id, "tc"))
        .await
        .expect("c");

    // A → B → C; merge flattens, so A and B both point straight at C.
    merge(&db.handle, &a.id, &b.id, now_secs(), now_secs())
        .await
        .expect("a→b");
    merge(&db.handle, &b.id, &c.id, now_secs(), now_secs())
        .await
        .expect("b→c");

    let session = seed_session(&db.handle, &user.id).await;
    session::set_device(&db.handle, &session.id, &c.id)
        .await
        .expect("link");

    let revoked = revoke(&db.handle, &c.id).await.expect("revoke");
    assert_eq!(revoked, 1);
    // The whole group is gone; no merged source re-surfaces as an empty entry.
    assert!(
        list_for_user(&db.pool, &user.id)
            .await
            .expect("list")
            .is_empty()
    );
    assert!(
        session::find_by_id(&db.pool, session.id.clone())
            .await
            .expect("find")
            .is_none()
    );
}

#[tokio::test]
async fn merge_moves_sessions_and_hides_the_source() {
    let db = test_db().await;
    let user = seed_user(&db.handle, "viewer", false).await;
    let source = insert(&db.handle, &new_device(&user.id, "token-old"))
        .await
        .expect("source");
    let target = insert(&db.handle, &new_device(&user.id, "token-new"))
        .await
        .expect("target");

    let session = seed_session(&db.handle, &user.id).await;
    session::set_device(&db.handle, &session.id, &source.id)
        .await
        .expect("link");

    merge(&db.handle, &source.id, &target.id, now_secs(), now_secs())
        .await
        .expect("merge");

    // The source is hidden; the target owns the moved session.
    let devices = list_for_user(&db.pool, &user.id).await.expect("list");
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].id, target.id);
    assert_eq!(devices[0].session_count, 1);

    // The moved session now points at the target device row.
    let linked = session::find_by_id(&db.pool, session.id.clone())
        .await
        .expect("find session")
        .expect("exists");
    assert_eq!(linked.device_id.as_ref(), Some(&target.id));
}

#[tokio::test]
async fn insert_mints_unique_ids() {
    let db = test_db().await;
    let user = seed_user(&db.handle, "viewer", false).await;
    let first = insert(&db.handle, &new_device(&user.id, "t1"))
        .await
        .expect("first");
    let second = insert(&db.handle, &new_device(&user.id, "t2"))
        .await
        .expect("second");
    assert_ne!(first.id, second.id);

    // A duplicate (user_id, token) is rejected.
    assert!(
        insert(&db.handle, &new_device(&user.id, "t1"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn deleting_a_device_nulls_its_session_links() {
    let db = test_db().await;
    let user = seed_user(&db.handle, "viewer", false).await;
    let device = insert(&db.handle, &new_device(&user.id, "t1"))
        .await
        .expect("device");
    let session = seed_session(&db.handle, &user.id).await;
    session::set_device(&db.handle, &session.id, &device.id)
        .await
        .expect("link");

    delete(&db.handle, &device.id).await.expect("delete");

    let row = session::find_by_id(&db.pool, session.id.clone())
        .await
        .expect("find")
        .expect("exists");
    assert!(row.device_id.is_none(), "FK sets the link to NULL");
}
