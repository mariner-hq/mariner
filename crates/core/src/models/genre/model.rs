//! Genre taxonomy and media-item-to-genre join operations.
//!
//! Genres attach at the `media_item_id` level uniformly for both movies and
//! TV. This means a TV show's genre is duplicated across every one of its
//! episode rows, in exchange for a single uniform join path.

use crate::domain::{GenreId, ItemId, MediaItemGenreId};

/// A single genre in the flat taxonomy.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Genre {
    pub id: GenreId,
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The entry a genre card borrows its artwork from — one visible item or show.
///
/// The pick is deterministic but arbitrary (a stable hash over the entry's id),
/// so the card's art never shuffles between reloads. The subject is a typed id
/// variant: "show" and "item" cannot be confused, and each id keeps its
/// newtype (ADR-024/030).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenreArtwork {
    /// A non-episode media item's poster.
    Item(crate::domain::ItemId),
    /// A TV show's poster (its own route serves it).
    Show(crate::domain::ShowId),
}

impl GenreArtwork {
    /// The subject's id as a string (the artwork cache's owner id).
    pub fn subject_id(&self) -> String {
        match self {
            Self::Item(id) => id.to_string(),
            Self::Show(id) => id.to_string(),
        }
    }

    /// Whether the subject is a show (the poster route differs).
    pub fn is_show(&self) -> bool {
        matches!(self, Self::Show(_))
    }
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
