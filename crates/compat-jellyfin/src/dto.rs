//! Private Jellyfin-shaped wire types.
//!
//! Every type here exists only at the HTTP boundary. Shapes follow the official
//! Jellyfin OpenAPI document (https://api.jellyfin.org/openapi/jellyfin-openapi-stable.json,
//! version 12.4.0): field names and required members are copied from the
//! `UserDto`, `AuthenticationResult`, `BaseItemDto`, `BaseItemDtoQueryResult`,
//! `MediaSourceInfo`, `PlaybackInfoResponse`, `PlaybackProgressInfo` and
//! `UserItemDataDto` schemas. Fields Mariner has no value for are omitted
//! rather than invented.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// `POST /Users/AuthenticateByName` request body.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AuthenticateUserByName {
    #[serde(default)]
    pub username: String,
    /// Jellyfin calls the plaintext password `Pw`.
    #[serde(default, rename = "Pw")]
    pub password: String,
}

/// `UserDto` (the subset the adapter can fill from a Mariner account/profile).
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UserDto {
    pub name: String,
    pub server_id: String,
    pub id: String,
    pub has_password: bool,
    pub policy: UserPolicyDto,
}

/// The subset of `UserPolicy` clients read for admin gating.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UserPolicyDto {
    pub is_administrator: bool,
    /// Required by the Jellyfin 12.4 schema, even though Mariner does not use
    /// provider-based authentication. Empty strings mean "not configured".
    pub authentication_provider_id: String,
    /// Required by the Jellyfin 12.4 schema; see above.
    pub password_reset_provider_id: String,
}

/// `AuthenticationResult`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AuthenticationResult {
    pub user: UserDto,
    pub access_token: String,
    pub server_id: String,
}

/// `BaseItemDtoQueryResult`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct BaseItemDtoQueryResult {
    pub items: Vec<BaseItemDto>,
    pub total_record_count: i64,
    pub start_index: i64,
}

/// `BaseItemDto` — the browse/detail subset.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct BaseItemDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub server_id: String,
    pub id: String,
    /// Jellyfin's `Type` discriminator (`Movie`, `Series`, `Episode`, ...).
    #[serde(rename = "Type")]
    pub item_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub official_rating: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub community_rating: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub production_year: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_time_ticks: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_index_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    pub is_folder: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recursive_item_count: Option<i64>,
    /// Presence of `Primary` tells the client to request
    /// `/Items/{id}/Images/Primary`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_tags: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backdrop_image_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_data: Option<UserItemDataDto>,
}

/// `UserItemDataDto`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UserItemDataDto {
    pub played: bool,
    pub playback_position_ticks: i64,
    pub play_count: i64,
    pub is_favorite: bool,
    /// Required by the schema.
    pub key: String,
    pub item_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub played_percentage: Option<f64>,
}

/// `PlaybackInfoResponse`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct PlaybackInfoResponse {
    pub media_sources: Vec<MediaSourceInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_session_id: Option<String>,
}

/// `MediaSourceInfo` — the fields the adapter can truthfully fill.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct MediaSourceInfo {
    pub protocol: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "Type")]
    pub source_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_time_ticks: Option<i64>,
    pub supports_direct_play: bool,
    pub supports_direct_stream: bool,
    pub supports_transcoding: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_streams: Option<Vec<MediaStreamDto>>,
}

/// `MediaStream` — the probed video/audio tracks.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct MediaStreamDto {
    #[serde(rename = "Type")]
    pub stream_type: String,
    pub index: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pixel_format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub average_frame_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_transfer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_range: Option<String>,
    pub is_default: bool,
}

/// `PlaybackProgressInfo` request body (the fields progress reporting uses).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct PlaybackProgressInfo {
    #[serde(default)]
    pub item_id: Option<String>,
    #[serde(default)]
    pub position_ticks: Option<i64>,
}
