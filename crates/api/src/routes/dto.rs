//! Shared response DTOs for library and item endpoints.
//!
//! These are distinct from internal domain structs so that future schema
//! changes to the database or domain model don't become API-breaking changes.

use mariner_core::models::library::Library;
use mariner_core::models::metadata_override::EffectiveMetadata;
use mariner_core::models::Genre;
use mariner_core::models::MediaItem;
use serde::Serialize;
use utoipa::ToSchema;

/// Lightweight genre reference for embedding in item responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GenreSummary {
    pub id: i64,
    pub name: String,
}

impl GenreSummary {
    /// Build from a domain genre.
    pub fn from_genre(genre: &Genre) -> Self {
        GenreSummary {
            id: genre.id,
            name: genre.name.clone(),
        }
    }
}

/// Extract genre summaries for a single item from a batch genre map.
///
/// Returns an empty `Vec` if the item has no genres or isn't in the map.
pub fn genre_summaries_from_batch(
    map: &std::collections::HashMap<i64, Vec<Genre>>,
    item_id: i64,
) -> Vec<GenreSummary> {
    map.get(&item_id)
        .map(|gs| gs.iter().map(GenreSummary::from_genre).collect())
        .unwrap_or_default()
}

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
    /// Genres tagged on this item (empty vec if none or not yet enriched).
    #[schema(required)]
    pub genres: Vec<GenreSummary>,
}

/// Paginated wrapper for item lists.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedItemsResponse {
    pub items: Vec<ItemResponse>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

/// A genre as exposed over the API — includes item count for UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct GenreResponse {
    pub id: i64,
    pub name: String,
    pub item_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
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

impl GenreResponse {
    /// Build a `GenreResponse` from a domain genre and its tagged-item count.
    pub fn from_genre(genre: &Genre, item_count: i64) -> Self {
        GenreResponse {
            id: genre.id,
            name: genre.name.clone(),
            item_count,
            created_at: genre.created_at,
            updated_at: genre.updated_at,
        }
    }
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
            genres: Vec::new(),
        }
    }

    /// Attach genre summaries to an item response.
    ///
    /// Call after [`from_item`] when genre data is available. Items without
    /// genres get an empty vec — callers don't need to conditionally call this.
    pub fn with_genres(mut self, genres: Vec<GenreSummary>) -> Self {
        self.genres = genres;
        self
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
