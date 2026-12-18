use super::*;
use std::ops::Deref;

/// A seeded session plus the raw bearer token that was hashed into the row.
/// Deref keeps `.id`/`.user_id` access identical to `Session`.
pub struct SeededSession {
    pub session: Session,
    pub token: String,
}
impl Deref for SeededSession {
    type Target = Session;
    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

/// A seeded device plus the raw token that was hashed into the row.
pub struct SeededDevice {
    pub token: String,
    pub device: crate::models::Device,
}
impl Deref for SeededDevice {
    type Target = crate::models::Device;
    fn deref(&self) -> &Self::Target {
        &self.device
    }
}

/// A seeded share token plus the one-time raw token.
pub struct SeededShareToken {
    pub token: String,
    pub share: ShareToken,
}
impl Deref for SeededShareToken {
    type Target = ShareToken;
    fn deref(&self) -> &Self::Target {
        &self.share
    }
}

/// `display_name` defaults to `username`. `password_hash` is a hardcoded PHC hash
/// for the string "password" — only meaningful for Argon2id verification tests;
/// most tests treat it as an opaque blob.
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

/// A fresh UUID v4 token, expiring 24 hours from now.
pub async fn seed_session(
    handle: &crate::write_actor::WriteActorHandle,
    user_id: &UserId,
) -> SeededSession {
    let now = now_secs();
    let token = uuid::Uuid::new_v4().to_string();
    let session = session::insert(
        handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: token.clone(),
            user_id: user_id.clone(),
            created_at: now,
            expires_at: now + 86_400,
        },
    )
    .await
    .expect("seed_session: insert must succeed");
    SeededSession { session, token }
}

/// Seed a client device for a user (fresh token + a neutral label).
pub async fn seed_device(
    handle: &crate::write_actor::WriteActorHandle,
    user_id: &UserId,
) -> SeededDevice {
    let now = now_secs();
    let token = uuid::Uuid::new_v4().to_string();
    let device = crate::models::device::insert(
        handle,
        &crate::models::NewDevice {
            id: crate::DeviceId::new(),
            user_id: user_id.clone(),
            token: token.clone(),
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
    .expect("seed_device: insert must succeed");
    SeededDevice { token, device }
}

/// A fresh token; `expires_at` and `revoked_at` default to `None`.
pub async fn seed_share_token_library(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    created_by: &UserId,
) -> SeededShareToken {
    let token = uuid::Uuid::new_v4().to_string();
    let share = share_token::insert(
        handle,
        &NewShareToken {
            id: ShareTokenId::new(),
            token: token.clone(),
            scope: ShareScope::Library,
            library_id: Some(library_id.clone()),
            item_id: None,
            created_by: created_by.clone(),
            created_at: now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("seed_share_token_library: insert must succeed");
    SeededShareToken { token, share }
}

/// A fresh token; `expires_at` and `revoked_at` default to `None`.
pub async fn seed_share_token_item(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    created_by: &UserId,
) -> SeededShareToken {
    let token = uuid::Uuid::new_v4().to_string();
    let share = share_token::insert(
        handle,
        &NewShareToken {
            id: ShareTokenId::new(),
            token: token.clone(),
            scope: ShareScope::Item,
            library_id: None,
            item_id: Some(item_id.clone()),
            created_by: created_by.clone(),
            created_at: now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("seed_share_token_item: insert must succeed");
    SeededShareToken { token, share }
}

/// Server scope grants every library.
pub async fn seed_share_token_server(
    handle: &crate::write_actor::WriteActorHandle,
    created_by: &UserId,
) -> SeededShareToken {
    let token = uuid::Uuid::new_v4().to_string();
    let share = share_token::insert(
        handle,
        &NewShareToken {
            id: ShareTokenId::new(),
            token: token.clone(),
            scope: ShareScope::Server,
            library_id: None,
            item_id: None,
            created_by: created_by.clone(),
            created_at: now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("seed_share_token_server: insert must succeed");
    SeededShareToken { token, share }
}
