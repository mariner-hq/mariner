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
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new user row.
#[derive(Debug, Clone)]
pub struct NewUser {
    pub username: String,
    pub password_hash: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub created_at: i64,
    pub updated_at: i64,
}
