use super::*;

/// Lightweight genre reference for embedding in item responses.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GenreSummary {
    pub id: String,
    /// Stable canonical taxonomy key (e.g. `science_fiction`). Clients use it
    /// to select their localized label; open-tail genres use an `open_*` key.
    pub key: String,
    /// Canonical English display name for catalog concepts; for open-tail
    /// genres, the provider's display label used as the English fallback.
    pub name: String,
}

impl GenreSummary {
    /// Build from a domain genre.
    pub fn from_genre(genre: &Genre) -> Self {
        GenreSummary {
            id: genre.id.to_string(),
            key: genre.key.clone(),
            name: genre.name.clone(),
        }
    }
}

/// A genre as exposed over the API — includes item count for UI badges and a
/// representative poster for the genre card.
#[derive(Debug, Serialize, ToSchema)]
pub struct GenreResponse {
    pub id: String,
    /// Stable canonical taxonomy key (e.g. `science_fiction`); open-tail
    /// genres use a deterministic ASCII `open_*` key.
    pub key: String,
    /// Canonical English display name for catalog concepts (provider label
    /// fallback for open-tail); clients localize by `key`.
    pub name: String,
    pub item_count: i64,
    pub image_url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl GenreResponse {
    /// Build a `GenreResponse` from a domain genre, its tagged-item count, and
    /// the representative entry its card borrows artwork from.
    pub fn from_genre(genre: &Genre, item_count: i64, artwork: Option<&GenreArtwork>) -> Self {
        GenreResponse {
            id: genre.id.to_string(),
            key: genre.key.clone(),
            name: genre.name.clone(),
            item_count,
            image_url: artwork.map(|art| match art {
                GenreArtwork::Show(show_id) => {
                    format!("/api/v1/shows/{show_id}/images/poster")
                }
                GenreArtwork::Item(item_id) => {
                    format!("/api/v1/items/{item_id}/images/poster")
                }
            }),
            created_at: genre.created_at,
            updated_at: genre.updated_at,
        }
    }
}
