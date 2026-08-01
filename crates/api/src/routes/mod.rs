//! Route definitions for the Mariner API.
//!
//! All routes are mounted under `/api/v1` in the main router.

pub mod dto;
pub mod genres;
pub mod health;
pub mod items;
pub mod libraries;
pub mod openapi;
pub mod people;
pub mod search;
pub mod smart_playlists;

use axum::routing::get;
use axum::Router;

/// Build the versioned API sub-router (`/api/v1/...`).
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/health", get(health::health_check))
        .route("/openapi.json", get(openapi::serve_spec))
        .route("/libraries", get(libraries::list_libraries))
        .route("/libraries/:id", get(libraries::get_library))
        .route("/libraries/:id/items", get(libraries::get_library_items))
        .route("/genres", get(genres::list_genres))
        .route("/genres/:id", get(genres::get_genre))
        .route("/genres/:id/items", get(genres::get_genre_items))
        .route("/people", get(people::list_people))
        .route("/people/:id", get(people::get_person))
        .route("/people/:id/credits", get(people::get_person_credits))
        .route("/items/:id", get(items::get_item))
        .route("/search", get(search::global_search))
        .route(
            "/smart-playlists",
            get(smart_playlists::list_playlists).post(smart_playlists::create_playlist),
        )
        .route(
            "/smart-playlists/:id",
            get(smart_playlists::get_playlist)
                .put(smart_playlists::update_playlist)
                .delete(smart_playlists::delete_playlist),
        )
        .route(
            "/smart-playlists/:id/items",
            get(smart_playlists::get_playlist_items),
        )
}
