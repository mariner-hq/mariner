//! Media-request DTOs — provider search, manual fallback, and the two inboxes.

use mariner_core::{
    AdminMediaRequest, MediaRequest, ProviderCandidate, ProviderMediaType, ProviderMetadata,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// One provider search hit shown in the request dialog.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MediaRequestCandidateResponse {
    /// Provider display name (lowercase, e.g. `"tmdb"`).
    pub provider: String,
    /// Provider-specific candidate id, used by preview/create.
    pub provider_id: String,
    pub title: String,
    pub year: Option<i64>,
    /// `"movie"` or `"tv"`.
    pub media_type: String,
}

impl MediaRequestCandidateResponse {
    pub fn from_candidate(candidate: &ProviderCandidate) -> Self {
        Self {
            provider: candidate.provider.clone(),
            provider_id: candidate.provider_id.clone(),
            title: candidate.title.clone(),
            year: candidate.year,
            media_type: provider_media_type(&candidate.media_type),
        }
    }
}

/// The server-fetched provider snapshot previewed before submitting.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MediaRequestPreviewResponse {
    pub provider: String,
    pub provider_id: String,
    pub media_type: String,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub runtime_minutes: Option<i64>,
    pub release_date: Option<String>,
    pub content_rating: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
}

impl MediaRequestPreviewResponse {
    pub fn from_metadata(metadata: &ProviderMetadata) -> Self {
        Self {
            provider: metadata.provider.to_ascii_lowercase(),
            provider_id: metadata.provider_id.clone(),
            media_type: provider_media_type(&metadata.media_type),
            title: metadata.title.clone(),
            year: metadata.year,
            overview: metadata.overview.clone(),
            poster_url: metadata.poster_url.clone(),
            runtime_minutes: metadata.runtime,
            release_date: metadata.release_date.clone(),
            content_rating: metadata.content_rating.clone(),
            vote_average: metadata.vote_average,
            vote_count: metadata.vote_count,
        }
    }
}

/// Body for `POST /api/v1/requests` — the selected provider candidate.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateMediaRequestRequest {
    /// Provider display name returned by the search.
    pub provider: String,
    /// Provider candidate id returned by the search.
    pub provider_id: String,
    /// `"movie"` or `"tv"`.
    pub media_type: String,
    /// Optional note for the admin.
    #[serde(default)]
    pub note: Option<String>,
}

/// Body for `POST /api/v1/requests/manual` — the provider-unavailable
/// fallback. The server accepts no provider snapshot here.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateManualMediaRequestRequest {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// One request row, shared by the requester list and the admin inbox.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MediaRequestResponse {
    pub id: String,
    /// `"provider"` or `"manual"`.
    pub source: String,
    pub title: String,
    /// Manual fallback only.
    pub description: Option<String>,
    pub provider: Option<String>,
    pub provider_id: Option<String>,
    /// `"movie"` / `"tv"`; null for manual requests.
    pub media_type: Option<String>,
    /// Provider synopsis only.
    pub overview: Option<String>,
    pub year: Option<i64>,
    pub poster_url: Option<String>,
    pub runtime_minutes: Option<i64>,
    pub release_date: Option<String>,
    pub content_rating: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    pub note: Option<String>,
    /// `"pending"`, `"added"`, `"declined"`, or `"exists"`.
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub resolved_at: Option<i64>,
}

impl MediaRequestResponse {
    pub fn from_request(request: &MediaRequest) -> Self {
        Self {
            id: request.id.to_string(),
            source: request.source.as_str().to_owned(),
            title: request.title.clone(),
            description: request.description.clone(),
            provider: request.provider.clone(),
            provider_id: request.provider_id.clone(),
            media_type: request.media_type.map(|kind| kind.as_str().to_owned()),
            overview: request.overview.clone(),
            year: request.year,
            poster_url: request.poster_url.clone(),
            runtime_minutes: request.runtime_minutes,
            release_date: request.release_date.clone(),
            content_rating: request.content_rating.clone(),
            vote_average: request.vote_average,
            vote_count: request.vote_count,
            note: request.note.clone(),
            status: request.status.as_str().to_owned(),
            created_at: request.created_at,
            updated_at: request.updated_at,
            resolved_at: request.resolved_at,
        }
    }
}

/// An admin inbox row: the request plus requester identity and an optional
/// existing-library entity match.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AdminMediaRequestResponse {
    pub request: MediaRequestResponse,
    pub requested_by: String,
    pub requester_username: String,
    pub requester_display_name: Option<String>,
    /// The library entity (`media_items.id` or `tv_shows.id`) whose provider
    /// key matches this provider request. Null for manual requests and for
    /// unenriched library titles.
    pub existing_entity_id: Option<String>,
}

impl AdminMediaRequestResponse {
    pub fn from_admin(row: &AdminMediaRequest) -> Self {
        Self {
            request: MediaRequestResponse::from_request(&row.request),
            requested_by: row.request.requested_by.to_string(),
            requester_username: row.requester_username.clone(),
            requester_display_name: row.requester_display_name.clone(),
            existing_entity_id: row.existing_entity_id.clone(),
        }
    }
}

/// The caller's own requests.
#[derive(Debug, Serialize, ToSchema)]
pub struct MediaRequestListResponse {
    pub items: Vec<MediaRequestResponse>,
    pub total: i64,
    pub page: i64,
    pub per_page: i64,
}

impl MediaRequestListResponse {
    pub fn new(items: Vec<MediaRequestResponse>, total: i64, page: i64, per_page: i64) -> Self {
        Self {
            items,
            total,
            page,
            per_page,
        }
    }
}

/// The admin inbox, including the pending badge count.
#[derive(Debug, Serialize, ToSchema)]
pub struct AdminMediaRequestListResponse {
    pub items: Vec<AdminMediaRequestResponse>,
    pub total: i64,
    pub page: i64,
    pub per_page: i64,
    pub pending_count: i64,
}

impl AdminMediaRequestListResponse {
    pub fn new(
        items: Vec<AdminMediaRequestResponse>,
        total: i64,
        page: i64,
        per_page: i64,
        pending_count: i64,
    ) -> Self {
        Self {
            items,
            total,
            page,
            per_page,
            pending_count,
        }
    }
}

/// Body for the admin resolve action.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ResolveMediaRequestRequest {
    /// `"added"`, `"declined"`, or `"exists"`.
    pub action: String,
}

fn provider_media_type(media_type: &ProviderMediaType) -> String {
    match media_type {
        ProviderMediaType::Movie => "movie".to_owned(),
        ProviderMediaType::Tv => "tv".to_owned(),
        ProviderMediaType::Music => "music".to_owned(),
        ProviderMediaType::Other(value) => value.clone(),
    }
}
