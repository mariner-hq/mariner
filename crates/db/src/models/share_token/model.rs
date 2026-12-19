//! Guest share token data model.

use crate::models::error::ModelError;
use crate::{ItemId, LibraryId, ShareTokenId, UserId};
use std::str::FromStr;

/// Bridge `ShareScope` to/from SQLite TEXT via its string representation.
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

/// What a share token grants: one library, one item, or every library. The
/// scope is chosen by the issuing admin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareScope {
    Library,
    Item,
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
/// Exactly one of `library_id` / `item_id` is set, matching `scope`; the schema
/// CHECK on `share_tokens` enforces that invariant. The raw bearer token is
/// returned once at creation and only its hash is persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareToken {
    /// Opaque management id — the revoke/purge key exposed to admins.
    pub id: ShareTokenId,
    pub scope: ShareScope,
    pub library_id: Option<LibraryId>,
    pub item_id: Option<ItemId>,
    pub created_by: UserId,
    pub created_at: i64,
    /// `None` = never expires.
    pub expires_at: Option<i64>,
    /// `None` = active.
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct NewShareToken {
    pub id: ShareTokenId,
    /// Raw bearer token, hashed by the repository before storage.
    pub token: String,
    pub scope: ShareScope,
    pub library_id: Option<LibraryId>,
    pub item_id: Option<ItemId>,
    pub created_by: UserId,
    pub created_at: i64,
    pub expires_at: Option<i64>,
}
