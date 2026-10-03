//! Data types for profiles; the repository lives in the sibling [`repo`] module.

use crate::domain::{ProfileId, UserId};
use crate::profile::ProfileKind;

/// A viewer profile — exactly one per account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: ProfileId,
    pub user_id: UserId,
    pub display_name: String,
    pub kind: ProfileKind,
    /// Built-in avatar key; `None` renders initials.
    pub avatar_key: Option<String>,
    /// Admin-set content ceiling; `None` = unrestricted.
    pub max_content_rating: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a profile.
#[derive(Debug, Clone)]
pub struct NewProfile {
    pub user_id: UserId,
    pub display_name: String,
    pub kind: ProfileKind,
    pub avatar_key: Option<String>,
    pub max_content_rating: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields an owner may edit on their own profile.
#[derive(Debug, Clone)]
pub struct UpdateProfile {
    pub display_name: String,
    pub avatar_key: Option<String>,
}

/// Fields an admin may edit on any profile (full replace).
#[derive(Debug, Clone)]
pub struct UpdateAdminProfile {
    pub display_name: String,
    pub kind: ProfileKind,
    pub avatar_key: Option<String>,
    pub max_content_rating: Option<String>,
}
