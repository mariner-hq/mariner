//! Data types for profiles; the repository lives in the sibling [`repo`] module.

use crate::{ProfileId, UserId};
use mariner_types::ProfileKind;

/// Exactly one per account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: ProfileId,
    pub user_id: UserId,
    pub display_name: String,
    pub kind: ProfileKind,
    /// `None` renders initials.
    pub avatar_key: Option<String>,
    /// `None` = persona preset / system default.
    pub theme_id: Option<String>,
    /// Admin-set content ceiling; `None` = unrestricted.
    pub max_content_rating: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewProfile {
    pub user_id: UserId,
    pub display_name: String,
    pub kind: ProfileKind,
    pub avatar_key: Option<String>,
    /// Account creation leaves it unset.
    pub theme_id: Option<String>,
    pub max_content_rating: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct UpdateProfile {
    pub display_name: String,
    pub avatar_key: Option<String>,
}

/// Full replace of the admin-editable fields.
#[derive(Debug, Clone)]
pub struct UpdateAdminProfile {
    pub display_name: String,
    pub kind: ProfileKind,
    pub avatar_key: Option<String>,
    pub max_content_rating: Option<String>,
}
