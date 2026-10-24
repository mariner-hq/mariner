//! Guest share token data model.

use crate::models::error::ModelError;
use crate::{ItemId, LibraryId, UserId};
use std::str::FromStr;

/// Bridge `ShareScope` to/from SQLite TEXT via its string representation —
/// same pattern as `SubtitleSource`/`LibraryType`.
impl sqlx::Type<sqlx::Sqlite> for ShareScope {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for ShareScope {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let s = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        ShareScope::from_str(&s).map_err(|e| e.to_string().into())
    }
}

/// What a share token grants access to: one library, one item, or the whole
/// server (every library). The scope is chosen by the issuing admin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareScope {
    /// Read/stream access to every item in one library.
    Library,
    /// Read/stream access to exactly one media item.
    Item,
    /// Read/stream access to every library on the server ("share my server").
    Server,
}

impl ShareScope {
    /// The SQL-compatible string representation (`'library'` / `'item'` /
    /// `'server'`).
    pub fn as_str(&self) -> &'static str {
        match self {
            ShareScope::Library => "library",
            ShareScope::Item => "item",
            ShareScope::Server => "server",
        }
    }
}

impl FromStr for ShareScope {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "library" => Ok(ShareScope::Library),
            "item" => Ok(ShareScope::Item),
            "server" => Ok(ShareScope::Server),
            other => Err(ModelError::InvalidFieldValue {
                field_name: "scope_type".into(),
                message: format!(
                    "unknown share scope type: {other} (expected 'library', 'item' or 'server')"
                ),
            }),
        }
    }
}

/// A guest share token row.
///
/// Exactly one of `library_id` / `item_id` is set, matching `scope` — the
/// schema-level CHECK in the `share_tokens` migration enforces this invariant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareToken {
    /// UUID v4 token (string — PRIMARY KEY in the share_tokens table).
    pub token: String,
    /// Whether the token is scoped to a library or a single item.
    pub scope: ShareScope,
    /// The shared library (`scope == Library`); `None` for item tokens.
    pub library_id: Option<LibraryId>,
    /// The shared item (`scope == Item`); `None` for library tokens.
    pub item_id: Option<ItemId>,
    /// The admin account that issued the token.
    pub created_by: UserId,
    /// Unix epoch seconds when the token was created.
    pub created_at: i64,
    /// Unix epoch seconds when the token expires; `None` = never expires.
    pub expires_at: Option<i64>,
    /// Unix epoch seconds when an admin revoked the token; `None` = active.
    pub revoked_at: Option<i64>,
}

/// Fields needed to create a new share token row.
#[derive(Debug, Clone)]
pub struct NewShareToken {
    pub token: String,
    pub scope: ShareScope,
    pub library_id: Option<LibraryId>,
    pub item_id: Option<ItemId>,
    pub created_by: UserId,
    pub created_at: i64,
    pub expires_at: Option<i64>,
}
