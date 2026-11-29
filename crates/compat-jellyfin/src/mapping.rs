//! Core → Jellyfin DTO mapping.
//!
//! All conversions in this crate live here so the route handlers stay thin and
//! the Jellyfin shapes never leak into Mariner types. Nothing is derived that
//! the core services cannot supply: missing values are omitted, not invented.

use crate::dto::{BaseItemDto, MediaStreamDto, UserDto, UserItemDataDto, UserPolicyDto};
use mariner_core::services::{EnrichedItem, LibraryWithCount, TechnicalInfoDetail};
use mariner_core::{LibraryType, MediaItem, PlaybackState, TvShow, User};
use std::collections::BTreeMap;
use std::path::Path;

/// Jellyfin time units: 10,000,000 ticks per second.
pub(crate) const TICKS_PER_SECOND: i64 = 10_000_000;

/// Convert fractional seconds to Jellyfin ticks, saturating instead of
/// wrapping on absurd client/probe input.
pub(crate) fn ticks_from_seconds(seconds: f64) -> i64 {
    if !seconds.is_finite() {
        return 0;
    }
    let ticks = (seconds * TICKS_PER_SECOND as f64).round();
    if ticks >= i64::MAX as f64 {
        i64::MAX
    } else if ticks <= i64::MIN as f64 {
        i64::MIN
    } else {
        ticks as i64
    }
}

/// Convert Jellyfin ticks to fractional seconds.
pub(crate) fn seconds_from_ticks(ticks: i64) -> f64 {
    ticks as f64 / TICKS_PER_SECOND as f64
}

/// The display name for an item: effective title when present, else the file
/// stem (never the full path).
pub(crate) fn item_name(item: &MediaItem, title: Option<&str>) -> String {
    if let Some(title) = title {
        if !title.trim().is_empty() {
            return title.to_owned();
        }
    }
    Path::new(&item.path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("Untitled")
        .to_owned()
}

/// The Jellyfin `Type` discriminator for a media file.
pub(crate) fn item_type(item: &MediaItem) -> &'static str {
    if item.season_id.is_some() {
        "Episode"
    } else if item.album_id.is_some() {
        "Audio"
    } else {
        "Movie"
    }
}

/// Jellyfin media type for a media file.
pub(crate) fn media_type(item: &MediaItem) -> &'static str {
    if item.album_id.is_some() {
        "Audio"
    } else {
        "Video"
    }
}

/// The container token from a file extension (Jellyfin reports the container,
/// not the MIME type).
pub(crate) fn container_from_path(path: &str) -> Option<String> {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .filter(|ext| !ext.is_empty())
}

/// A browse/detail item.
pub(crate) fn base_item_from_enriched(enriched: &EnrichedItem, server_id: &str) -> BaseItemDto {
    let item = &enriched.item;
    let metadata = enriched.metadata.as_ref();
    let title = metadata.map(|m| m.title.as_str());
    let name = item_name(item, title);

    let mut image_tags = BTreeMap::new();
    let has_poster = metadata
        .and_then(|m| m.poster_url.as_deref())
        .is_some_and(|url| !url.trim().is_empty());
    if has_poster {
        image_tags.insert("Primary".to_owned(), image_tag(item.updated_at));
    }
    let has_backdrop = metadata
        .and_then(|m| m.backdrop_url.as_deref())
        .is_some_and(|url| !url.trim().is_empty());

    BaseItemDto {
        name: Some(name),
        server_id: server_id.to_owned(),
        id: item.id.to_string(),
        item_type: item_type(item).to_owned(),
        container: container_from_path(&item.path),
        overview: metadata.and_then(|m| m.overview.clone()),
        official_rating: metadata.and_then(|m| m.content_rating.clone()),
        community_rating: metadata.and_then(|m| m.vote_average),
        production_year: metadata.and_then(|m| m.year),
        // The metadata runtime is minutes; probe data is authoritative for
        // playback and is filled by PlaybackInfo instead.
        run_time_ticks: metadata
            .and_then(|m| m.runtime)
            .map(|minutes| ticks_from_seconds(minutes as f64 * 60.0)),
        index_number: item.episode_number,
        parent_index_number: None,
        parent_id: Some(
            item.season_id
                .as_ref()
                .map(|season| season.to_string())
                .unwrap_or_else(|| item.library_id.to_string()),
        ),
        series_id: None,
        series_name: None,
        season_id: item.season_id.as_ref().map(|season| season.to_string()),
        genres: enriched
            .genres
            .iter()
            .map(|genre| genre.name.clone())
            .collect(),
        is_folder: false,
        media_type: Some(media_type(item).to_owned()),
        collection_type: None,
        child_count: None,
        recursive_item_count: None,
        image_tags: (!image_tags.is_empty()).then_some(image_tags),
        backdrop_image_tags: has_backdrop.then(|| vec![image_tag(item.updated_at)]),
        user_data: None,
    }
}

/// A series (library TV entry or show detail).
pub(crate) fn base_item_from_show(
    show: &TvShow,
    season_count: i64,
    episode_count: Option<i64>,
    server_id: &str,
) -> BaseItemDto {
    let mut image_tags = BTreeMap::new();
    if show
        .poster_url
        .as_deref()
        .is_some_and(|url| !url.trim().is_empty())
    {
        image_tags.insert("Primary".to_owned(), image_tag(show.updated_at));
    }
    let has_backdrop = show
        .backdrop_url
        .as_deref()
        .is_some_and(|url| !url.trim().is_empty());

    BaseItemDto {
        name: Some(show.title.clone()),
        server_id: server_id.to_owned(),
        id: show.id.to_string(),
        item_type: "Series".to_owned(),
        container: None,
        overview: show.overview.clone(),
        official_rating: show.content_rating.clone(),
        community_rating: show.score,
        production_year: show.year,
        run_time_ticks: show
            .average_runtime
            .map(|minutes| ticks_from_seconds(minutes as f64 * 60.0)),
        index_number: None,
        parent_index_number: None,
        parent_id: Some(show.library_id.to_string()),
        series_id: None,
        series_name: Some(show.title.clone()),
        season_id: None,
        genres: Vec::new(),
        is_folder: true,
        media_type: Some("Video".to_owned()),
        collection_type: None,
        child_count: Some(season_count),
        recursive_item_count: episode_count,
        image_tags: (!image_tags.is_empty()).then_some(image_tags),
        backdrop_image_tags: has_backdrop.then(|| vec![image_tag(show.updated_at)]),
        user_data: None,
    }
}

/// A library folder (`CollectionFolder`), the top level of `GET /Items`.
pub(crate) fn base_item_from_library(library: &LibraryWithCount, server_id: &str) -> BaseItemDto {
    BaseItemDto {
        name: Some(library.library.name.clone()),
        server_id: server_id.to_owned(),
        id: library.library.id.to_string(),
        item_type: "CollectionFolder".to_owned(),
        container: None,
        overview: None,
        official_rating: None,
        community_rating: None,
        production_year: None,
        run_time_ticks: None,
        index_number: None,
        parent_index_number: None,
        parent_id: None,
        series_id: None,
        series_name: None,
        season_id: None,
        genres: Vec::new(),
        is_folder: true,
        media_type: None,
        collection_type: Some(collection_type(library.library.r#type).to_owned()),
        child_count: Some(library.item_count),
        recursive_item_count: Some(library.item_count),
        image_tags: None,
        backdrop_image_tags: None,
        user_data: None,
    }
}

fn collection_type(value: LibraryType) -> &'static str {
    match value {
        LibraryType::Movie => "movies",
        LibraryType::Tv => "tvshows",
        LibraryType::Music => "music",
        LibraryType::Other => "folders",
    }
}

fn image_tag(updated_at: i64) -> String {
    format!("{updated_at:x}")
}

/// A Jellyfin `UserDto` for a Mariner account.
pub(crate) fn user_dto(user: &User, server_id: &str) -> UserDto {
    UserDto {
        name: user
            .display_name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| user.username.clone()),
        server_id: server_id.to_owned(),
        id: user.id.to_string(),
        // Mariner accounts are password-backed unless they are OIDC-only
        // (empty hash); the validated-session snapshot deliberately omits the
        // hash, so report the common case.
        has_password: true,
        policy: UserPolicyDto {
            is_administrator: user.is_admin,
            authentication_provider_id: String::new(),
            password_reset_provider_id: String::new(),
        },
    }
}

/// Build `UserItemDataDto` from the viewer's resume state and favorite flag.
pub(crate) fn user_item_data(
    item_id: &mariner_core::ItemId,
    state: Option<&PlaybackState>,
    is_favorite: bool,
) -> UserItemDataDto {
    let played = state.is_some_and(|state| state.completed);
    let position_seconds = state.map(|state| state.position_seconds).unwrap_or(0.0);
    let duration_seconds = state.map(|state| state.duration_seconds).unwrap_or(0.0);
    let played_percentage = (duration_seconds > 0.0)
        .then(|| (position_seconds / duration_seconds * 100.0).clamp(0.0, 100.0));

    UserItemDataDto {
        played,
        playback_position_ticks: ticks_from_seconds(position_seconds),
        play_count: state.map(|state| state.play_count).unwrap_or(0),
        is_favorite,
        key: item_id.to_string(),
        item_id: item_id.to_string(),
        played_percentage,
    }
}

/// The probed video/audio tracks as Jellyfin `MediaStream`s.
pub(crate) fn media_streams(info: &TechnicalInfoDetail) -> Vec<MediaStreamDto> {
    let summary = &info.summary;
    let mut streams = Vec::new();

    let has_video = summary.video_codec.is_some()
        || summary.resolution_width.is_some()
        || summary.resolution_height.is_some();
    if has_video {
        let video_range = match summary.color_transfer.as_deref() {
            Some("smpte2084") | Some("arib-std-b67") => Some("HDR".to_owned()),
            Some(_) => Some("SDR".to_owned()),
            None => None,
        };
        streams.push(MediaStreamDto {
            stream_type: "Video".to_owned(),
            index: 0,
            codec: summary.video_codec.clone(),
            language: None,
            channels: None,
            sample_rate: None,
            width: summary.resolution_width,
            height: summary.resolution_height,
            profile: summary.video_profile.clone(),
            pixel_format: summary.video_pix_fmt.clone(),
            average_frame_rate: summary.video_frame_rate,
            color_transfer: summary.color_transfer.clone(),
            video_range,
            is_default: true,
        });
    }

    for (position, track) in info.audio_tracks.iter().enumerate() {
        streams.push(MediaStreamDto {
            stream_type: "Audio".to_owned(),
            index: track.track_index,
            codec: track.codec.clone(),
            language: track.language.clone(),
            channels: track.channels,
            // The summary carries the primary audio stream's sample rate only.
            sample_rate: (position == 0)
                .then_some(summary.audio_sample_rate)
                .flatten(),
            width: None,
            height: None,
            profile: None,
            pixel_format: None,
            average_frame_rate: None,
            color_transfer: None,
            video_range: None,
            is_default: position == 0,
        });
    }

    streams
}
