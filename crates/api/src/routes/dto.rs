//! Shared response DTOs for library and item endpoints.
//!
//! These are distinct from internal domain structs so that future schema
//! changes to the database or domain model don't become API-breaking changes.

use mariner_core::models::library::Library;
use mariner_core::models::metadata_override::EffectiveMetadata;
use mariner_core::models::MediaItem;
use serde::Serialize;
use utoipa::ToSchema;

/// A library as exposed over the API — does not include internal-only fields.
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryResponse {
    pub id: i64,
    pub name: String,
    pub r#type: String,
    pub item_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A media item with its effective metadata merged in.
#[derive(Debug, Serialize, ToSchema)]
pub struct ItemResponse {
    // Item fields
    pub id: i64,
    pub library_id: i64,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub missing_since: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    // Effective metadata (merged from provider + overrides)
    #[schema(required)]
    pub title: Option<String>,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    /// TV season this episode belongs to (MAR-017); NULL for movies/music.
    pub season_id: Option<i64>,
    /// Episode number within its season (MAR-017); NULL for movies/music.
    pub episode_number: Option<i64>,
    /// Album this track belongs to (MAR-018); NULL for movies/TV.
    pub album_id: Option<i64>,
    /// Track number within its album (MAR-018); NULL for movies/TV.
    pub track_number: Option<i64>,
    pub has_overrides: bool,
}

/// Paginated wrapper for item lists.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedItemsResponse {
    pub items: Vec<ItemResponse>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

/// Response body for the health-check endpoint.
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthResponse {
    /// Always "ok" when the server is healthy.
    pub status: String,
}

// ---------------------------------------------------------------------------
// Constructors
// ---------------------------------------------------------------------------

impl HealthResponse {
    /// Return the standard healthy response.
    pub fn healthy() -> Self {
        HealthResponse {
            status: "ok".to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Constructors
// ---------------------------------------------------------------------------

impl LibraryResponse {
    /// Build a `LibraryResponse` from a domain library and its item count.
    ///
    /// Centralises the domain-to-DTO mapping so handlers don't repeat the
    /// field-by-field assignment.
    pub fn from_library(lib: &Library, item_count: i64) -> Self {
        LibraryResponse {
            id: lib.id,
            name: lib.name.clone(),
            r#type: lib.r#type.as_str().to_owned(),
            item_count,
            created_at: lib.created_at,
            updated_at: lib.updated_at,
        }
    }
}

impl ItemResponse {
    /// Build an `ItemResponse` from a media item and optional effective metadata.
    ///
    /// When `meta` is `None`, all metadata fields are set to `None` and
    /// `has_overrides` is `false`. This centralises the mapping so that
    /// handlers don't repeat the field-by-field assignment.
    pub fn from_item(item: &MediaItem, meta: Option<&EffectiveMetadata>) -> Self {
        ItemResponse {
            id: item.id,
            library_id: item.library_id,
            path: item.path.clone(),
            size: item.size,
            mtime: item.mtime,
            missing_since: item.missing_since,
            season_id: item.season_id,
            episode_number: item.episode_number,
            album_id: item.album_id,
            track_number: item.track_number,
            created_at: item.created_at,
            updated_at: item.updated_at,
            title: meta.map(|m| m.title.clone()),
            year: meta.and_then(|m| m.year),
            runtime: meta.and_then(|m| m.runtime),
            overview: meta.and_then(|m| m.overview.clone()),
            poster_url: meta.and_then(|m| m.poster_url.clone()),
            provider_id: meta.and_then(|m| m.provider_id.clone()),
            provider: meta.and_then(|m| m.provider.clone()),
            release_date: meta.and_then(|m| m.release_date.clone()),
            vote_average: meta.and_then(|m| m.vote_average),
            vote_count: meta.and_then(|m| m.vote_count),
            has_overrides: meta.map(|m| m.has_overrides).unwrap_or(false),
        }
    }
}

/// Parameters for building a paginated items response.
pub struct PaginatedItemsParams {
    pub items: Vec<ItemResponse>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

impl PaginatedItemsResponse {
    /// Build a paginated response from the items list and pagination metadata.
    pub fn from_items(params: PaginatedItemsParams) -> Self {
        PaginatedItemsResponse {
            items: params.items,
            total: params.total,
            offset: params.offset,
            limit: params.limit,
        }
    }
}
