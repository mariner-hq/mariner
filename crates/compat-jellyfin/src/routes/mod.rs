//! Route modules, mounted at the Jellyfin root paths.

mod images;
mod items;
mod playback;
mod user_state;
mod users;

use crate::state::JellyfinState;
use axum::Router;

pub(crate) fn router(state: JellyfinState) -> Router {
    Router::new()
        .merge(users::router())
        .merge(items::router())
        .merge(images::router())
        .merge(playback::router())
        .merge(user_state::router())
        .with_state(state)
}
