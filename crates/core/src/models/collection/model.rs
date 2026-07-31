//! Data types for collections (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).

use crate::domain::{CollectionId, ItemId, UserId};

/// A user-owned collection (playlist) of media items.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Collection {
    pub id: CollectionId,
    pub name: String,
    pub owner_user_id: UserId,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new collection row.
#[derive(Debug, Clone)]
pub struct NewCollection {
    pub name: String,
    pub owner_user_id: UserId,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A single membership row linking a media item to a collection.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct CollectionItem {
    pub id: i64,
    pub collection_id: CollectionId,
    pub media_item_id: ItemId,
    pub position: i64,
    pub created_at: i64,
}

/// Fields needed to add an item to a collection.
#[derive(Debug, Clone)]
pub struct NewCollectionItem {
    pub collection_id: CollectionId,
    pub media_item_id: ItemId,
    pub position: i64,
    pub created_at: i64,
}
