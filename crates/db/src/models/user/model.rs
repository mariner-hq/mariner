//! Data types for users.

use crate::UserId;

/// An authentication-ready user model. The password is an Argon2id PHC hash
/// stored as an opaque string; this struct never sees the plaintext.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct User {
    pub id: UserId,
    pub username: String,
    pub password_hash: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    /// Argon2id PHC hash of the short numeric PIN that temporarily lifts the
    /// content restriction for a session; `NULL` = no PIN configured. Separate
    /// from the account password.
    pub pin_hash: Option<String>,
    /// Consecutive failed PIN override attempts, reset on success or when the
    /// lock expires.
    pub pin_failed_attempts: i64,
    /// Unix seconds until which the PIN override is locked; `NULL` = not locked.
    /// Per-account, so re-login cannot reset it.
    pub pin_locked_until: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A user account's public identity with no credential material. Read-only
/// admin surfaces that only need "who" load this projection instead of [`User`].
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct UserIdentity {
    pub id: UserId,
    pub username: String,
    pub display_name: Option<String>,
}

/// The parental-control fields are deliberately absent: new accounts always
/// start with no PIN (the DB defaults), and an admin sets one later through the
/// user-update path. The content ceiling lives on the account's profile.
#[derive(Debug, Clone)]
pub struct NewUser {
    pub username: String,
    pub password_hash: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub created_at: i64,
    pub updated_at: i64,
}
