//! Genre taxonomy and the media-item↔genre join.
//!
//! Genres attach at the `media_item_id` level for movies and TV alike, so a
//! show's genres are duplicated onto every episode row in exchange for one
//! uniform join path.

use crate::{GenreId, ItemId, MediaItemGenreId};

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Genre {
    pub id: GenreId,
    /// Stable canonical concept key (e.g. `action`, `science_fiction`).
    pub key: String,
    /// Canonical English display name for catalog concepts; open-tail concepts
    /// keep the provider's display label as the English fallback. Client i18n
    /// supplies localized labels keyed by `key`.
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The entry a genre card borrows its artwork from — one visible item or show.
///
/// The pick is arbitrary but stable across reloads. The subject is a typed id
/// variant so "show" and "item" cannot be confused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenreArtwork {
    Item(crate::ItemId),
    /// A TV show's poster (its own route serves it).
    Show(crate::ShowId),
}

impl GenreArtwork {
    /// The subject's id as a string (the artwork cache's owner id).
    pub fn subject_id(&self) -> String {
        match self {
            Self::Item(id) => id.to_string(),
            Self::Show(id) => id.to_string(),
        }
    }

    /// Whether the subject is a show (its poster route differs).
    pub fn is_show(&self) -> bool {
        matches!(self, Self::Show(_))
    }
}

#[derive(Debug, Clone)]
pub struct NewGenre {
    pub key: String,
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemGenre {
    pub id: MediaItemGenreId,
    pub media_item_id: ItemId,
    pub genre_id: GenreId,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewMediaItemGenre {
    pub media_item_id: ItemId,
    pub genre_id: GenreId,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct FindItemsByGenreParams {
    pub genre_id: GenreId,
    pub offset: i64,
    pub limit: i64,
}
