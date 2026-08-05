//! Genre taxonomy and media-item-to-genre join operations (MAR-019).
//!
//! Genres attach at the `media_item_id` level uniformly for both movies and
//! TV — see MAR-019 design decision for the rejected alternative (show-level
//! genres for TV). This means a TV show's genre is duplicated across every
//! one of its episode rows, in exchange for a single uniform join path.

use crate::domain::{GenreId, ItemId, MediaItemGenreId};

/// A single genre in the flat taxonomy.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Genre {
    pub id: GenreId,
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new genre row.
#[derive(Debug, Clone)]
pub struct NewGenre {
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A join-row linking a media item to a genre.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemGenre {
    pub id: MediaItemGenreId,
    pub media_item_id: ItemId,
    pub genre_id: GenreId,
    pub created_at: i64,
}

/// Fields needed to tag a media item with a genre.
#[derive(Debug, Clone)]
pub struct NewMediaItemGenre {
    pub media_item_id: ItemId,
    pub genre_id: GenreId,
    pub created_at: i64,
}

/// Parameters for a paginated reverse genre→item lookup.
#[derive(Debug, Clone)]
pub struct FindItemsByGenreParams {
    pub genre_id: GenreId,
    pub offset: i64,
    pub limit: i64,
}
