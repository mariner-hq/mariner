//! Collection data types; the repository lives in the sibling [`repo`] module.

use crate::models::error::ModelError;
use crate::{CollectionId, CollectionItemId, ItemId, ShowId, UserId};

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Collection {
    pub id: CollectionId,
    pub name: String,
    pub owner_user_id: UserId,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields are private: the only construction path is [`NewCollection::builder`],
/// which requires every field and rejects an empty name.
#[derive(Debug, Clone)]
pub struct NewCollection {
    name: String,
    owner_user_id: UserId,
    created_at: i64,
    updated_at: i64,
}

impl NewCollection {
    pub fn builder() -> NewCollectionBuilder {
        NewCollectionBuilder::default()
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn owner_user_id(&self) -> UserId {
        self.owner_user_id.clone()
    }
    pub fn created_at(&self) -> i64 {
        self.created_at
    }
    pub fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

/// Builder for [`NewCollection`]; all four fields are required and `name` must
/// not be blank.
#[derive(Debug, Clone, Default)]
pub struct NewCollectionBuilder {
    name: Option<String>,
    owner_user_id: Option<UserId>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
}

impl NewCollectionBuilder {
    pub fn name(mut self, value: impl Into<String>) -> Self {
        self.name = Some(value.into());
        self
    }
    pub fn owner_user_id(mut self, value: UserId) -> Self {
        self.owner_user_id = Some(value);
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

    pub fn build(self) -> Result<NewCollection, ModelError> {
        let name = self
            .name
            .ok_or(ModelError::InvalidModel("missing required field: name"))?;
        if name.trim().is_empty() {
            return Err(ModelError::InvalidModel("field 'name' must not be empty"));
        }
        Ok(NewCollection {
            name,
            owner_user_id: self.owner_user_id.ok_or(ModelError::InvalidModel(
                "missing required field: owner_user_id",
            ))?,
            created_at: self.created_at.ok_or(ModelError::InvalidModel(
                "missing required field: created_at",
            ))?,
            updated_at: self.updated_at.ok_or(ModelError::InvalidModel(
                "missing required field: updated_at",
            ))?,
        })
    }
}

/// A membership row linking a media item **or** a TV show to a collection.
/// Exactly one of the two ids is set (schema CHECK) — shows join as a unit,
/// never as episodes.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct CollectionItem {
    pub id: CollectionItemId,
    pub collection_id: CollectionId,
    pub media_item_id: Option<ItemId>,
    pub show_id: Option<ShowId>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewCollectionItem {
    pub collection_id: CollectionId,
    pub media_item_id: Option<ItemId>,
    pub show_id: Option<ShowId>,
    pub created_at: i64,
}
