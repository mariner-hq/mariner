//! Shared response DTOs for library and item endpoints.
//!
//! These are distinct from internal domain structs so that future schema
//! changes to the database or domain model don't become API-breaking changes.

use mariner_core::models::library::Library;
use mariner_core::models::metadata_override::EffectiveMetadata;
use mariner_core::models::person::{CastWithPerson, CrewWithPerson};
use mariner_core::models::Genre;
use mariner_core::models::MediaItem;
use mariner_core::models::Person;
use mariner_core::models::SmartPlaylist;
use mariner_core::services::{EnrichedItem, PaginatedItemsResult};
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
            id: genre.id.as_i64(),
            name: genre.name.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Cast & crew summary types (MAR-020)
// ---------------------------------------------------------------------------

/// Lightweight cast reference for embedding in item responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CastSummary {
    pub id: i64,
    pub person_id: i64,
    pub name: String,
    pub character_name: Option<String>,
    pub headshot_url: Option<String>,
    pub billing_order: Option<i64>,
}

impl CastSummary {
    /// Build from a domain cast-with-person join row.
    pub fn from_cast_with_person(c: &CastWithPerson) -> Self {
        CastSummary {
            id: c.id,
            person_id: c.person_id.as_i64(),
            name: c.name.clone(),
            character_name: c.character_name.clone(),
            headshot_url: c.headshot_url.clone(),
            billing_order: c.billing_order,
        }
    }
}

/// Lightweight crew reference for embedding in item responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CrewSummary {
    pub id: i64,
    pub person_id: i64,
    pub name: String,
    pub job: String,
    pub headshot_url: Option<String>,
}

impl CrewSummary {
    /// Build from a domain crew-with-person join row.
    pub fn from_crew_with_person(c: &CrewWithPerson) -> Self {
        CrewSummary {
            id: c.id,
            person_id: c.person_id.as_i64(),
            name: c.name.clone(),
            job: c.job.clone(),
            headshot_url: c.headshot_url.clone(),
        }
    }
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
    /// Content rating (e.g. "PG-13", "TV-MA"); NULL when unknown (MAR-023).
    pub content_rating: Option<String>,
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
    /// Cast (actors) credited on this item, ordered by billing_order.
    #[schema(required)]
    pub cast: Vec<CastSummary>,
    /// Crew (directors, writers, etc.) credited on this item, ordered by job.
    #[schema(required)]
    pub crew: Vec<CrewSummary>,
}

/// Paginated wrapper for item lists.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedItemsResponse {
    pub items: Vec<ItemResponse>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

/// A smart playlist as exposed over the API (MAR-026).
///
/// `rules` is the stored JSON verbatim — the same `[{field, operator, value}]`
/// shape sent in the request — so the API is a faithful pass-through of the
/// saved-query contract.
#[derive(Debug, Serialize, ToSchema)]
pub struct SmartPlaylistResponse {
    pub id: i64,
    pub name: String,
    pub rules: serde_json::Value,
    /// Result-level ordering; `null` means the default (`added_desc`).
    pub sort_order: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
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

/// A person as exposed over the API — includes credit count for UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct PersonResponse {
    pub id: i64,
    pub name: String,
    pub provider_id: Option<String>,
    pub headshot_url: Option<String>,
    pub credit_count: i64,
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

impl SmartPlaylistResponse {
    /// Build a `SmartPlaylistResponse` from a domain smart playlist.
    pub fn from_playlist(playlist: &SmartPlaylist) -> Self {
        SmartPlaylistResponse {
            id: playlist.id.as_i64(),
            name: playlist.name.clone(),
            // Stored rules are guaranteed valid JSON (create-time validation
            // plus the schema's json_valid CHECK), so decoding them to a
            // Value is infallible at this boundary.
            rules: playlist.rules.0.clone(),
            sort_order: playlist.sort_order.clone(),
            created_at: playlist.created_at,
            updated_at: playlist.updated_at,
        }
    }
}

impl GenreResponse {
    /// Build a `GenreResponse` from a domain genre and its tagged-item count.
    pub fn from_genre(genre: &Genre, item_count: i64) -> Self {
        GenreResponse {
            id: genre.id.as_i64(),
            name: genre.name.clone(),
            item_count,
            created_at: genre.created_at,
            updated_at: genre.updated_at,
        }
    }
}

impl PersonResponse {
    /// Build a `PersonResponse` from a domain person and their credit count.
    pub fn from_person(person: &Person, credit_count: i64) -> Self {
        PersonResponse {
            id: person.id.as_i64(),
            name: person.name.clone(),
            provider_id: person.provider_id.clone(),
            headshot_url: person.headshot_url.clone(),
            credit_count,
            created_at: person.created_at,
            updated_at: person.updated_at,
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
            id: lib.id.as_i64(),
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
            id: item.id.as_i64(),
            library_id: item.library_id.as_i64(),
            path: item.path.clone(),
            size: item.size,
            mtime: item.mtime,
            missing_since: item.missing_since,
            season_id: item.season_id.map(|s| s.as_i64()),
            episode_number: item.episode_number,
            album_id: item.album_id.map(|a| a.as_i64()),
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
            content_rating: meta.and_then(|m| m.content_rating.clone()),
            has_overrides: meta.map(|m| m.has_overrides).unwrap_or(false),
            genres: Vec::new(),
            cast: Vec::new(),
            crew: Vec::new(),
        }
    }

    /// Attach genre summaries to an item response.
    ///
    /// Call after [`ItemResponse::from_item`] when genre data is available. Items without
    /// genres get an empty vec — callers don't need to conditionally call this.
    pub fn with_genres(mut self, genres: Vec<GenreSummary>) -> Self {
        self.genres = genres;
        self
    }

    /// Attach cast summaries to an item response.
    pub fn with_cast(mut self, cast: Vec<CastSummary>) -> Self {
        self.cast = cast;
        self
    }

    /// Attach crew summaries to an item response.
    pub fn with_crew(mut self, crew: Vec<CrewSummary>) -> Self {
        self.crew = crew;
        self
    }

    /// Build an `ItemResponse` from an already-enriched domain item.
    ///
    /// Centralises the domain-to-DTO mapping for enriched items so handlers
    /// never assemble the genre/cast/crew summaries themselves.
    pub fn from_enriched(enriched: &EnrichedItem) -> Self {
        ItemResponse::from_item(&enriched.item, enriched.metadata.as_ref())
            .with_genres(
                enriched
                    .genres
                    .iter()
                    .map(GenreSummary::from_genre)
                    .collect(),
            )
            .with_cast(
                enriched
                    .cast
                    .iter()
                    .map(CastSummary::from_cast_with_person)
                    .collect(),
            )
            .with_crew(
                enriched
                    .crew
                    .iter()
                    .map(CrewSummary::from_crew_with_person)
                    .collect(),
            )
    }
}

impl PaginatedItemsResponse {
    /// Build a paginated response from a service-level paginated result.
    pub fn from_result(result: PaginatedItemsResult) -> Self {
        PaginatedItemsResponse {
            items: result
                .items
                .iter()
                .map(ItemResponse::from_enriched)
                .collect(),
            total: result.total,
            offset: result.offset,
            limit: result.limit,
        }
    }
}
