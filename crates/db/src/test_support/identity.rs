use super::*;

/// Seed a user with sensible defaults.
///
/// `display_name` defaults to `username`. `password_hash` is a hardcoded PHC
/// hash for the string "password" (only meaningful for Argon2id verification
/// tests — most tests treat the hash as an opaque blob).
pub async fn seed_user(
    handle: &crate::write_actor::WriteActorHandle,
    username: &str,
    is_admin: bool,
) -> User {
    let now = now_secs();
    user::insert(
        handle,
        &NewUser {
            username: username.to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$c29tZXNhbHQ$RdescudvJCsgt3ub+b+dWRWJT1e8LlNnR5GbMfIHrUM"
                .to_owned(),
            display_name: Some(username.to_owned()),
            is_admin,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_user: insert must succeed")
}

/// Seed an authentication session for a user.
///
/// `token` defaults to a fresh UUID v4 string. `created_at` defaults to
/// `now_secs`. `expires_at` defaults to `created_at + 86400` (24 hours).
pub async fn seed_session(
    handle: &crate::write_actor::WriteActorHandle,
    user_id: &UserId,
) -> Session {
    let now = now_secs();
    let token = uuid::Uuid::new_v4().to_string();
    session::insert(
        handle,
        &NewSession {
            id: crate::SessionId::new(),
            token,
            user_id: user_id.clone(),
            created_at: now,
            expires_at: now + 86_400,
        },
    )
    .await
    .expect("seed_session: insert must succeed")
}

/// Seed a client device for a user (fresh token + a neutral label).
pub async fn seed_device(
    handle: &crate::write_actor::WriteActorHandle,
    user_id: &UserId,
) -> crate::models::Device {
    let now = now_secs();
    crate::models::device::insert(
        handle,
        &crate::models::NewDevice {
            id: crate::DeviceId::new(),
            user_id: user_id.clone(),
            token: uuid::Uuid::new_v4().to_string(),
            kind: "web".to_owned(),
            label: Some("Test device".to_owned()),
            platform: Some("Test".to_owned()),
            browser: Some("Test".to_owned()),
            model: None,
            first_seen_at: now,
            last_seen_at: now,
        },
    )
    .await
    .expect("seed_device: insert must succeed")
}

/// Seed a library-scoped share token.
///
/// `token` defaults to a fresh UUID v4 string. `expires_at` and `revoked_at`
/// default to `None`.
pub async fn seed_share_token_library(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    created_by: &UserId,
) -> ShareToken {
    let token = uuid::Uuid::new_v4().to_string();
    share_token::insert(
        handle,
        &NewShareToken {
            token,
            scope: ShareScope::Library,
            library_id: Some(library_id.clone()),
            item_id: None,
            created_by: created_by.clone(),
            created_at: now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("seed_share_token_library: insert must succeed")
}

/// Seed an item-scoped share token.
///
/// `token` defaults to a fresh UUID v4 string. `expires_at` and `revoked_at`
/// default to `None`.
pub async fn seed_share_token_item(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    created_by: &UserId,
) -> ShareToken {
    let token = uuid::Uuid::new_v4().to_string();
    share_token::insert(
        handle,
        &NewShareToken {
            token,
            scope: ShareScope::Item,
            library_id: None,
            item_id: Some(item_id.clone()),
            created_by: created_by.clone(),
            created_at: now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("seed_share_token_item: insert must succeed")
}

/// Seed a server-scoped share token (grants every library).
pub async fn seed_share_token_server(
    handle: &crate::write_actor::WriteActorHandle,
    created_by: &UserId,
) -> ShareToken {
    let token = uuid::Uuid::new_v4().to_string();
    share_token::insert(
        handle,
        &NewShareToken {
            token,
            scope: ShareScope::Server,
            library_id: None,
            item_id: None,
            created_by: created_by.clone(),
            created_at: now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("seed_share_token_server: insert must succeed")
}
