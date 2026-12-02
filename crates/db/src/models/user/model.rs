//! Data types for users; the repository lives in the sibling [`repo`] module.

use crate::UserId;

/// An authentication-ready user model.
/// Password hashing (Argon2id, PHC format) — this struct stores the hash as
/// an opaque string only.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct User {
    pub id: UserId,
    pub username: String,
    pub password_hash: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    /// Argon2id PHC hash of the short numeric PIN used to temporarily lift
    /// the content restriction for a session; NULL = no PIN configured.
    /// Separate from the account password.
    pub pin_hash: Option<String>,
    /// Consecutive failed PIN override attempts. Reset on a successful PIN
    /// entry or when the lock expires.
    pub pin_failed_attempts: i64,
    /// Unix epoch seconds until which the PIN override is locked after too
    /// many failed attempts; NULL = not locked. Per-account, so re-login
    /// cannot reset it.
    pub pin_locked_until: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A user account's public identity — id, username, display name — with no
/// credential material. Read-only admin surfaces that only need "who" load
/// this projection instead of the full [`User`].
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct UserIdentity {
    pub id: UserId,
    pub username: String,
    pub display_name: Option<String>,
}

/// Fields needed to create a new user row.
///
/// The parental-control fields (`pin_hash`) are deliberately absent here —
/// new accounts always start with no PIN, which the DB defaults encode. An
/// admin sets them later through the user-update path. The content ceiling
/// lives on the account's profile, not here.
#[derive(Debug, Clone)]
pub struct NewUser {
    pub username: String,
    pub password_hash: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub created_at: i64,
    pub updated_at: i64,
}
