//! Adapter state — the Mariner services the Jellyfin-shaped routes compose.
//!
//! The state owns no second source of truth: sessions, users, media, playback
//! progress and favorites all live in the canonical Mariner services. The only
//! adapter-local values are the server id Jellyfin clients expect to see on
//! every payload and the optional image cache service.

use mariner_core::services::{
    AuthService, BrowseService, FavoriteService, ImageService, ItemService, LibraryService,
    PlaybackService, ShowService, StreamService, TechnicalInfoService, UserService,
};
use mariner_core::WriteActorHandle;
use sqlx::SqlitePool;
use std::sync::Arc;

/// Default server id reported to Jellyfin clients.
///
/// Jellyfin clients only require the value to be stable within a server; they
/// use it to invalidate cached data across server identities. A host that
/// fronts several Mariner instances may override it.
pub const DEFAULT_SERVER_ID: &str = "mariner";

/// Everything the adapter routes need.
///
/// The services are cheap `Clone`s over a shared pool, so cloning the state
/// per request is cheap. The write-capable services must have a
/// [`WriteActorHandle`] attached (via [`JellyfinState::with_write_actor`])
/// before authentication, progress or favorite routes can succeed.
#[derive(Clone)]
pub struct JellyfinState {
    pub(crate) auth: AuthService,
    pub(crate) users: UserService,
    pub(crate) browse: BrowseService,
    pub(crate) items: ItemService,
    pub(crate) technical: TechnicalInfoService,
    pub(crate) libraries: LibraryService,
    pub(crate) shows: ShowService,
    pub(crate) favorites: FavoriteService,
    pub(crate) playback: PlaybackService,
    pub(crate) stream: StreamService,
    pub(crate) images: Option<ImageService>,
    pub(crate) server_id: Arc<str>,
    write_actor: Option<WriteActorHandle>,
}

impl JellyfinState {
    /// Build a state over an existing pool.
    ///
    /// Writes (login sessions, progress, favorites, played state) go through
    /// the single-writer actor; attach it with
    /// [`Self::with_write_actor`] before serving traffic.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            auth: AuthService::new(pool.clone()),
            users: UserService::new(pool.clone()),
            browse: BrowseService::new(pool.clone()),
            items: ItemService::new(pool.clone()),
            technical: TechnicalInfoService::new(pool.clone()),
            libraries: LibraryService::new(pool.clone()),
            shows: ShowService::new(pool.clone()),
            favorites: FavoriteService::new(pool.clone()),
            playback: PlaybackService::new(pool.clone()),
            stream: StreamService::new(pool),
            images: None,
            server_id: Arc::from(DEFAULT_SERVER_ID),
            write_actor: None,
        }
    }

    /// Attach the shared write actor to every service that writes.
    ///
    /// Called once during wiring (the binary or a host application), after the
    /// actor has spawned.
    pub fn with_write_actor(mut self, handle: &WriteActorHandle) -> Self {
        self.write_actor = Some(handle.clone());
        self.auth = self.auth.with_write_actor(handle.clone());
        self.users = self.users.with_write_actor(handle.clone());
        self.items = self.items.with_write_actor(handle.clone());
        self.libraries = self.libraries.with_write_actor(handle.clone());
        self.favorites = self.favorites.with_write_actor(handle.clone());
        self.playback = self.playback.with_write_actor(handle.clone());
        self
    }

    /// Attach the local artwork cache. Without it, the image routes answer 503
    /// (Jellyfin clients then fall back to their own placeholders).
    pub fn with_images(mut self, images: ImageService) -> Self {
        // Late attachment is common in host wiring; the image cache needs the
        // same actor to record cache state.
        let images = match &self.write_actor {
            Some(handle) => images.with_write_actor(handle.clone()),
            None => images,
        };
        self.images = Some(images);
        self
    }

    /// Override the server id reported to clients.
    pub fn with_server_id(mut self, server_id: impl Into<String>) -> Self {
        self.server_id = Arc::from(server_id.into());
        self
    }

    /// The server id reported to clients.
    pub fn server_id(&self) -> &str {
        &self.server_id
    }
}
