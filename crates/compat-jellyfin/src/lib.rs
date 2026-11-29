//! Jellyfin-compatible HTTP adapter (0.1.0 subset).
//!
//! This crate maps a deliberately small, read-mostly slice of Jellyfin-shaped
//! HTTP onto Mariner's core services. It is **not** a second native API: the
//! Mariner API, DTOs, auth model and identifier types remain canonical, and
//! every Jellyfin-shaped type in this crate is private (`dto`) and converted at
//! the boundary.
//!
//! # Supported subset
//!
//! ```text
//! POST /Users/AuthenticateByName
//! GET  /Users/Me
//! GET  /Items
//! GET  /Items/{itemId}
//! GET  /Items/{itemId}/Images/{imageType}
//! GET  /Items/{itemId}/PlaybackInfo
//! POST /Sessions/Playing/Progress
//! POST /UserPlayedItems/{itemId}        (DELETE = unplayed)
//! POST /UserFavoriteItems/{itemId}      (DELETE = unfavorite)
//! GET  /Videos/{itemId}/stream          (direct-play bytes; the URL shape
//!                                        reported by PlaybackInfo)
//! ```
//!
//! Admin, plugin, live-TV, sync and transcode-profile-negotiation endpoints are
//! deliberately out of scope. See `README.md` for the boundary and the known
//! gaps.
//!
//! # Wiring
//!
//! ```ignore
//! let state = JellyfinState::new(pool).with_write_actor(&handle);
//! let app = mariner_compat_jellyfin::router(state);
//! ```

pub mod error;
pub mod state;

mod auth;
mod dto;
mod mapping;
mod routes;
#[cfg(test)]
mod test_support;

pub use error::AdapterError;
pub use state::JellyfinState;

/// Build the Jellyfin-compatible router.
///
/// The routes are mounted at the root (`/Users/...`, `/Items/...`, ...) because
/// that is the shape Jellyfin clients expect. A host that mounts this router
/// must therefore reserve those prefixes; Mariner's native API stays under
/// `/api/v1`.
pub fn router(state: JellyfinState) -> axum::Router {
    routes::router(state)
}
