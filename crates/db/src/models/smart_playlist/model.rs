//! Data types for smart playlists.
//!
//! A smart playlist is a saved [`BrowseQuery`](crate::models::browse_query): a
//! name, a filtered subtree and a sort-key list, evaluated on every read by the
//! same engine a live browse uses.

use crate::models::browse_query::{FilterNode, SortKeys};
use crate::models::error::ModelError;
use crate::{SmartPlaylistId, UserId};
use sqlx::FromRow;
use sqlx::types::Json;

/// A user-owned smart playlist (rule-based, evaluated at read time).
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct SmartPlaylist {
    pub id: SmartPlaylistId,
    pub owner_user_id: UserId,
    pub name: String,
    /// The saved filter tree, or `None` for a match-everything playlist.
    ///
    /// `json_valid(rules)` is enforced at the schema level and `sqlx` decodes
    /// the stored JSON to a typed [`FilterNode`] here, so readers never re-parse.
    pub rules: Json<Option<FilterNode>>,
    /// `None` means the engine default (title ascending).
    pub sorts: Option<SortKeys>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields are private; [`NewSmartPlaylist::builder`] is the only construction
/// path. `rules` absent means a match-everything playlist.
#[derive(Debug, Clone)]
pub struct NewSmartPlaylist {
    owner_user_id: UserId,
    name: String,
    rules: Option<FilterNode>,
    sorts: Option<SortKeys>,
    created_at: i64,
    updated_at: i64,
}

impl NewSmartPlaylist {
    /// Start building a new smart playlist.
    pub fn builder() -> NewSmartPlaylistBuilder {
        NewSmartPlaylistBuilder::default()
    }

    pub fn owner_user_id(&self) -> UserId {
        self.owner_user_id.clone()
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn rules(&self) -> Option<&FilterNode> {
        self.rules.as_ref()
    }
    pub fn sorts(&self) -> Option<&SortKeys> {
        self.sorts.as_ref()
    }
    pub fn created_at(&self) -> i64 {
        self.created_at
    }
    pub fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

/// Builder for [`NewSmartPlaylist`].
#[derive(Debug, Clone, Default)]
pub struct NewSmartPlaylistBuilder {
    owner_user_id: Option<UserId>,
    name: Option<String>,
    rules: Option<FilterNode>,
    sorts: Option<SortKeys>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
}

impl NewSmartPlaylistBuilder {
    pub fn owner_user_id(mut self, value: UserId) -> Self {
        self.owner_user_id = Some(value);
        self
    }
    pub fn name(mut self, value: impl Into<String>) -> Self {
        self.name = Some(value.into());
        self
    }
    pub fn rules(mut self, value: Option<FilterNode>) -> Self {
        self.rules = value;
        self
    }
    pub fn sorts(mut self, value: Option<SortKeys>) -> Self {
        self.sorts = value;
        self
    }
    pub fn created_at(mut self, value: i64) -> Self {
        self.created_at = Some(value);
        self
    }
    pub fn updated_at(mut self, value: i64) -> Self {
        self.updated_at = Some(value);
        self
    }

    /// Build the smart playlist, rejecting missing fields and an empty name.
    pub fn build(self) -> Result<NewSmartPlaylist, ModelError> {
        let name = self
            .name
            .ok_or(ModelError::InvalidModel("missing required field: name"))?;
        if name.trim().is_empty() {
            return Err(ModelError::InvalidModel("field 'name' must not be empty"));
        }
        Ok(NewSmartPlaylist {
            owner_user_id: self.owner_user_id.ok_or(ModelError::InvalidModel(
                "missing required field: owner_user_id",
            ))?,
            name,
            rules: self.rules,
            sorts: self.sorts,
            created_at: self.created_at.ok_or(ModelError::InvalidModel(
                "missing required field: created_at",
            ))?,
            updated_at: self.updated_at.ok_or(ModelError::InvalidModel(
                "missing required field: updated_at",
            ))?,
        })
    }
}
