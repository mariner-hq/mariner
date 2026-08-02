//! Data types for users (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).

use crate::domain::UserId;

/// An authentication-ready user model.
/// Password hashing (Argon2id, PHC format) is MAR-025 — this struct
/// stores the hash as an opaque string only.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct User {
    pub id: UserId,
    pub username: String,
    pub password_hash: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    /// Admin-set maximum content rating this account may view (MAR-034);
    /// NULL = unrestricted.
    pub max_content_rating: Option<String>,
    /// Argon2id PHC hash of the short numeric PIN used to temporarily lift
    /// the content restriction for a session (MAR-034); NULL = no PIN
    /// configured. Separate from the account password.
    pub pin_hash: Option<String>,
    /// Consecutive failed PIN override attempts (MAR-034 production
    /// hardening). Reset on a successful PIN entry or when the lock expires.
    pub pin_failed_attempts: i64,
    /// Unix epoch seconds until which the PIN override is locked after too
    /// many failed attempts; NULL = not locked. Per-account, so re-login
    /// cannot reset it.
    pub pin_locked_until: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new user row.
///
/// MAR-034 note: the parental-control fields (`max_content_rating`,
/// `pin_hash`) are deliberately absent here — new accounts always start
/// unrestricted with no PIN, which the DB defaults encode. An admin sets
/// them later through the user-update path.
#[derive(Debug, Clone)]
pub struct NewUser {
    pub username: String,
    pub password_hash: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub created_at: i64,
    pub updated_at: i64,
}
