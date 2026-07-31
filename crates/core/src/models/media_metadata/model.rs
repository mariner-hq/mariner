use crate::domain::ItemId;

/// Provider-sourced metadata for a media item.
/// One row per media item — original provider values are never overwritten;
/// manual edits go into `metadata_overrides`.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaMetadata {
    pub id: i64,
    pub media_item_id: ItemId,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new metadata row.
#[derive(Debug, Clone)]
pub struct NewMediaMetadata {
    pub media_item_id: ItemId,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields that can be updated on an existing metadata row.
#[derive(Debug, Clone)]
pub struct UpdateMediaMetadata {
    pub media_item_id: ItemId,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
}

/// Parameters for upserting provider-sourced metadata.
#[derive(Clone)]
pub struct UpsertMetadata<'a> {
    pub media_item_id: ItemId,
    pub metadata: &'a crate::metadata::ProviderMetadata,
}
