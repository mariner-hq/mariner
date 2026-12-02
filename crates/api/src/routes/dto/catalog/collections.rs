use super::*;

/// A user-owned collection as exposed over the API — includes item count for
/// UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct CollectionResponse {
    pub id: String,
    pub name: String,
    pub item_count: i64,
    /// Whether the list request's `contains_item_id`/`contains_show_id` target
    /// is a member of this collection — `None` when no membership probe ran.
    pub contains_target: Option<bool>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl CollectionResponse {
    /// Build a `CollectionResponse` from a domain collection and its item count.
    pub fn from_collection(collection: &Collection, item_count: i64) -> Self {
        CollectionResponse {
            id: collection.id.to_string(),
            name: collection.name.clone(),
            item_count,
            contains_target: None,
            created_at: collection.created_at,
            updated_at: collection.updated_at,
        }
    }

    /// Build a response from a service-level collection-with-count (carries
    /// the membership-probe flag).
    pub fn from_collection_with_count(c: &CollectionWithCount) -> Self {
        CollectionResponse {
            id: c.collection.id.to_string(),
            name: c.collection.name.clone(),
            item_count: c.item_count,
            contains_target: c.contains_target,
            created_at: c.collection.created_at,
            updated_at: c.collection.updated_at,
        }
    }
}
