use super::*;

/// One manual metadata override as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct OverrideResponse {
    pub field_name: String,
    pub override_value: String,
    pub updated_at: i64,
}

/// The raw provider metadata row as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProviderMetadataResponse {
    pub id: String,
    pub media_item_id: String,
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
    pub content_rating: Option<String>,
    pub needs_review: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The metadata-override view of one item: raw provider row + override rows.
#[derive(Debug, Serialize, ToSchema)]
pub struct MetadataDetailResponse {
    /// The raw provider row (`null` when the item has not been enriched).
    pub provider: Option<ProviderMetadataResponse>,
    #[schema(required)]
    pub overrides: Vec<OverrideResponse>,
}

impl OverrideResponse {
    /// Build an `OverrideResponse` from a domain override row.
    pub fn from_override(override_row: &MetadataOverride) -> Self {
        OverrideResponse {
            field_name: override_row.field_name.clone(),
            override_value: override_row.override_value.clone(),
            updated_at: override_row.updated_at,
        }
    }
}

impl ProviderMetadataResponse {
    /// Build a `ProviderMetadataResponse` from a domain metadata row.
    pub fn from_metadata(metadata: &MediaMetadata) -> Self {
        ProviderMetadataResponse {
            id: metadata.id.to_string(),
            media_item_id: metadata.media_item_id.to_string(),
            title: metadata.title.clone(),
            year: metadata.year,
            runtime: metadata.runtime,
            overview: metadata.overview.clone(),
            poster_url: metadata.poster_url.clone(),
            provider_id: metadata.provider_id.clone(),
            provider: metadata.provider.clone(),
            release_date: metadata.release_date.clone(),
            vote_average: metadata.vote_average,
            vote_count: metadata.vote_count,
            content_rating: metadata.content_rating.clone(),
            needs_review: metadata.needs_review,
            created_at: metadata.created_at,
            updated_at: metadata.updated_at,
        }
    }
}

impl MetadataDetailResponse {
    /// Build a `MetadataDetailResponse` from a service-level override detail.
    pub fn from_detail(detail: &mariner_core::services::OverrideDetail) -> Self {
        MetadataDetailResponse {
            provider: detail
                .provider
                .as_ref()
                .map(ProviderMetadataResponse::from_metadata),
            overrides: detail
                .overrides
                .iter()
                .map(OverrideResponse::from_override)
                .collect(),
        }
    }
}
