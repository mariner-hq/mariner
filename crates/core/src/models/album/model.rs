//! Data types for albums (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).

use crate::domain::{AlbumId, ArtistId};
use crate::models::error::ModelError;

/// An album belonging to an artist.
/// Links to an artist via `artist_id`. Albums are populated by the enrichment
/// pipeline (MAR-024), not by the scanner.
///
/// **Known simplification:** No disc-number support in v1. Multi-disc albums
/// with colliding track numbers (e.g. two discs each with "track 1") are not
/// handled — revisit if it matters in practice.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Album {
    pub id: AlbumId,
    pub artist_id: ArtistId,
    pub title: String,
    pub year: Option<i64>,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new album row.
///
/// ADR-026: fields are private and the only construction path is
/// [`NewAlbum::builder`], which requires every non-optional field and rejects
/// an empty `title`. The repository layer reads fields through the `pub(crate)`
/// accessors below.
#[derive(Debug, Clone)]
pub struct NewAlbum {
    artist_id: ArtistId,
    title: String,
    year: Option<i64>,
    provider_id: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl NewAlbum {
    /// Start building a new album (ADR-026).
    pub fn builder() -> NewAlbumBuilder {
        NewAlbumBuilder::default()
    }

    // Accessors used by the repository layer when binding INSERT parameters.
    pub(crate) fn artist_id(&self) -> ArtistId {
        self.artist_id.clone()
    }
    pub(crate) fn title(&self) -> &str {
        &self.title
    }
    pub(crate) fn year(&self) -> Option<i64> {
        self.year
    }
    pub(crate) fn provider_id(&self) -> Option<&str> {
        self.provider_id.as_deref()
    }
    pub(crate) fn created_at(&self) -> i64 {
        self.created_at
    }
    pub(crate) fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

/// Builder for [`NewAlbum`] (ADR-026).
///
/// Every non-optional field (`artist_id`, `title`, `created_at`, `updated_at`)
/// must be set before [`build`](Self::build) succeeds, and `title` must not be
/// empty.
#[derive(Debug, Clone, Default)]
pub struct NewAlbumBuilder {
    artist_id: Option<ArtistId>,
    title: Option<String>,
    year: Option<i64>,
    provider_id: Option<String>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
}

impl NewAlbumBuilder {
    pub fn artist_id(mut self, value: ArtistId) -> Self {
        self.artist_id = Some(value);
        self
    }
    pub fn title(mut self, value: impl Into<String>) -> Self {
        self.title = Some(value.into());
        self
    }
    pub fn year(mut self, value: Option<i64>) -> Self {
        self.year = value;
        self
    }
    pub fn provider_id(mut self, value: Option<String>) -> Self {
        self.provider_id = value;
        self
    }
    pub fn created_at(mut self, value: i64) -> Self {
        self.created_at = Some(value);
        self
    }
    pub fn updated_at(mut self, value: i64) -> Self {
        self.updated_at = Some(value);
        self
    }

    /// Build the album, rejecting missing fields and an empty title.
    pub fn build(self) -> Result<NewAlbum, ModelError> {
        let title = self
            .title
            .ok_or(ModelError::InvalidModel("missing required field: title"))?;
        if title.trim().is_empty() {
            return Err(ModelError::InvalidModel("field 'title' must not be empty"));
        }
        Ok(NewAlbum {
            title,
            artist_id: self.artist_id.ok_or(ModelError::InvalidModel(
                "missing required field: artist_id",
            ))?,
            year: self.year,
            provider_id: self.provider_id,
            created_at: self.created_at.ok_or(ModelError::InvalidModel(
                "missing required field: created_at",
            ))?,
            updated_at: self.updated_at.ok_or(ModelError::InvalidModel(
                "missing required field: updated_at",
            ))?,
        })
    }
}
