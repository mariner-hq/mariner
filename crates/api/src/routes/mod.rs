//! Route definitions for the Mariner API.
//!
//! All routes are mounted under `/api/v1` in the main router.
//!
//! # Sub-router convention
//!
//! Every resource module exposes its own `pub fn router() -> Router<AppState>`
//! registering its full paths (identical to the `#[utoipa::path]` annotations,
//! so the served route and the documented route can never drift). This file
//! only composes them via [`Router::merge`] — adding a resource means adding a
//! module and one `.merge()` line here, never a growing list of `.route()`
//! calls.

pub mod browse;
pub mod collections;
pub mod downloads;
pub mod dto;
pub mod enrichment;
pub mod favorites;
pub mod genres;
pub mod health;
pub mod hls;
pub mod home;
pub mod images;
pub mod items;
pub mod libraries;
pub mod markers;
pub mod music;
pub mod openapi;
pub mod overrides;
pub mod pagination;
pub mod party;
pub mod people;
pub mod playback;
pub mod scan;
pub mod search;
pub mod share;
pub mod shows;
pub mod smart_playlists;
pub mod stream;
pub mod subtitles;
pub mod technical_info;
pub mod trickplay;

pub mod auth;
pub mod me;
pub mod users;

pub mod activity_feed;
pub mod admin;
pub mod backups;
pub mod events;
pub mod webhooks;

pub mod serve;
pub mod sessions;
pub mod settings;
pub mod system;

#[cfg(test)]
mod parental_tests;

use axum::Router;

/// Build the versioned API sub-router (`/api/v1/...`).
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .merge(health::router())
        .merge(openapi::router())
        .merge(home::router())
        .merge(browse::router())
        .merge(libraries::router())
        .merge(scan::router())
        .merge(items::router())
        .merge(genres::router())
        .merge(people::router())
        .merge(search::router())
        .merge(share::router())
        .merge(smart_playlists::router())
        .merge(stream::router())
        .merge(subtitles::router())
        .merge(collections::router())
        .merge(favorites::router())
        .merge(overrides::router())
        .merge(technical_info::router())
        .merge(markers::router())
        .merge(trickplay::router())
        .merge(shows::router())
        .merge(music::router())
        .merge(playback::router())
        .merge(party::router())
        .merge(enrichment::router())
        .merge(hls::router())
        .merge(images::router())
        .merge(downloads::router())
        .merge(auth::router())
        .merge(me::router())
        .merge(users::router())
        .merge(sessions::router())
        .merge(settings::router())
        .merge(system::router())
        .merge(activity_feed::router())
        .merge(events::router())
        .merge(webhooks::router())
        .merge(admin::router())
        .merge(backups::router())
}
