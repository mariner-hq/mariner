use crate::domain::{AlbumId, ArtistId, GenreId, ItemId, LibraryId, PersonId, SeasonId, ShowId};
use crate::models::error::ModelError;

/// An individual media file discovered during a scan.
/// Links to a library via `library_id`.
///
/// For TV episodes, `season_id` and `episode_number` are populated (MAR-017).
/// Movies and music items keep both `NULL` — the schema enforces this with a
/// partial unique index on `(season_id, episode_number)`.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItem {
    pub id: ItemId,
    pub library_id: LibraryId,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    /// `NULL` if the file is present on disk; a Unix timestamp if the file
    /// was found missing during a scan. Set by the scanner (MAR-005); never
    /// hard-deleted per ADR-011.
    pub missing_since: Option<i64>,
    /// `NULL` for movies/music; the TV season this episode belongs to (MAR-017).
    pub season_id: Option<SeasonId>,
    /// `NULL` for movies/music; the episode number within its season (MAR-017).
    pub episode_number: Option<i64>,
    /// `NULL` for movies/TV; the album this track belongs to (MAR-018).
    pub album_id: Option<AlbumId>,
    /// `NULL` for movies/TV; the track number within its album (MAR-018).
    pub track_number: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new media item row.
///
/// ADR-026: fields are private and the only construction path is
/// [`NewMediaItem::builder`], which requires every non-optional field and
/// rejects an empty `path`. The repository layer reads fields through the
/// `pub(crate)` accessors below.
#[derive(Debug, Clone)]
pub struct NewMediaItem {
    library_id: LibraryId,
    path: String,
    size: i64,
    mtime: i64,
    season_id: Option<SeasonId>,
    episode_number: Option<i64>,
    album_id: Option<AlbumId>,
    track_number: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

impl NewMediaItem {
    /// Start building a new media item (ADR-026).
    pub fn builder() -> NewMediaItemBuilder {
        NewMediaItemBuilder::default()
    }

    // Accessors used by the repository layer when binding INSERT parameters.
    pub(crate) fn library_id(&self) -> LibraryId {
        self.library_id.clone()
    }
    pub(crate) fn path(&self) -> &str {
        &self.path
    }
    pub(crate) fn size(&self) -> i64 {
        self.size
    }
    pub(crate) fn mtime(&self) -> i64 {
        self.mtime
    }
    pub(crate) fn season_id(&self) -> Option<SeasonId> {
        self.season_id.clone()
    }
    pub(crate) fn episode_number(&self) -> Option<i64> {
        self.episode_number
    }
    pub(crate) fn album_id(&self) -> Option<AlbumId> {
        self.album_id.clone()
    }
    pub(crate) fn track_number(&self) -> Option<i64> {
        self.track_number
    }
    pub(crate) fn created_at(&self) -> i64 {
        self.created_at
    }
    pub(crate) fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

/// Builder for [`NewMediaItem`] (ADR-026).
///
/// Every non-optional field must be set before [`build`](Self::build) succeeds;
/// the optional TV/music linkage fields (`season_id`, `episode_number`,
/// `album_id`, `track_number`) default to `None`.
#[derive(Debug, Clone, Default)]
pub struct NewMediaItemBuilder {
    library_id: Option<LibraryId>,
    path: Option<String>,
    size: Option<i64>,
    mtime: Option<i64>,
    season_id: Option<SeasonId>,
    episode_number: Option<i64>,
    album_id: Option<AlbumId>,
    track_number: Option<i64>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
}

impl NewMediaItemBuilder {
    pub fn library_id(mut self, value: LibraryId) -> Self {
        self.library_id = Some(value);
        self
    }
    pub fn path(mut self, value: impl Into<String>) -> Self {
        self.path = Some(value.into());
        self
    }
    pub fn size(mut self, value: i64) -> Self {
        self.size = Some(value);
        self
    }
    pub fn mtime(mut self, value: i64) -> Self {
        self.mtime = Some(value);
        self
    }
    pub fn season_id(mut self, value: Option<SeasonId>) -> Self {
        self.season_id = value;
        self
    }
    pub fn episode_number(mut self, value: Option<i64>) -> Self {
        self.episode_number = value;
        self
    }
    pub fn album_id(mut self, value: Option<AlbumId>) -> Self {
        self.album_id = value;
        self
    }
    pub fn track_number(mut self, value: Option<i64>) -> Self {
        self.track_number = value;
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

    /// Build the media item, rejecting missing required fields and an empty path.
    pub fn build(self) -> Result<NewMediaItem, ModelError> {
        let path = self
            .path
            .ok_or(ModelError::InvalidModel("missing required field: path"))?;
        if path.trim().is_empty() {
            return Err(ModelError::InvalidModel("field 'path' must not be empty"));
        }
        Ok(NewMediaItem {
            library_id: self.library_id.ok_or(ModelError::InvalidModel(
                "missing required field: library_id",
            ))?,
            path,
            size: self
                .size
                .ok_or(ModelError::InvalidModel("missing required field: size"))?,
            mtime: self
                .mtime
                .ok_or(ModelError::InvalidModel("missing required field: mtime"))?,
            season_id: self.season_id,
            episode_number: self.episode_number,
            album_id: self.album_id,
            track_number: self.track_number,
            created_at: self.created_at.ok_or(ModelError::InvalidModel(
                "missing required field: created_at",
            ))?,
            updated_at: self.updated_at.ok_or(ModelError::InvalidModel(
                "missing required field: updated_at",
            ))?,
        })
    }
}

/// A media item joined with its library data.
/// Flat struct for `sqlx::FromRow` compatibility with a JOIN query.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemWithLibrary {
    pub id: ItemId,
    pub library_id: LibraryId,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub season_id: Option<SeasonId>,
    pub episode_number: Option<i64>,
    pub album_id: Option<AlbumId>,
    pub track_number: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub library_name: String,
    pub library_type: String,
}

/// Thin struct for the scanner's preload step — carries the fields needed
/// to detect changes without fetching the full row.
#[derive(Debug, Clone)]
pub struct ScanPreload {
    pub id: ItemId,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub missing_since: Option<i64>,
}

/// Sort order for paginated library item listings (MAR-101 adds `Added` for
/// the home screen's "Recently added" row; `Path` remains the default so the
/// existing browse surface is unchanged).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryItemSort {
    /// By filesystem path (stable, deterministic — the pre-existing default).
    #[default]
    Path,
    /// By insert recency (newest first) — `ORDER BY created_at DESC, id DESC`.
    Added,
}

/// Parameters for paginated media item queries.
#[derive(Debug, Clone)]
pub struct FindPaginated {
    pub library_id: LibraryId,
    pub offset: i64,
    pub limit: i64,
    pub sort: LibraryItemSort,
}

/// Parameters for finding media items tagged with a given genre, paginated.
#[derive(Debug, Clone)]
pub struct FindByGenrePaginated {
    pub genre_id: GenreId,
    pub offset: i64,
    pub limit: i64,
}

/// Parameters for finding media items a person is credited in, paginated.
#[derive(Debug, Clone)]
pub struct FindByPersonPaginated {
    pub person_id: PersonId,
    pub offset: i64,
    pub limit: i64,
}

/// Pagination parameters for the episodes of a single TV season (MAR-017).
pub struct FindBySeasonIdPaginated {
    pub season_id: SeasonId,
    pub offset: i64,
    pub limit: i64,
}

/// Pagination parameters for all episodes of a TV show (MAR-017).
pub struct FindByShowIdPaginated {
    pub show_id: ShowId,
    pub offset: i64,
    pub limit: i64,
}

/// Pagination parameters for the tracks of a single album (MAR-018).
pub struct FindByAlbumIdPaginated {
    pub album_id: AlbumId,
    pub offset: i64,
    pub limit: i64,
}

/// Pagination parameters for all tracks of an artist, across albums (MAR-018).
pub struct FindByArtistIdPaginated {
    pub artist_id: ArtistId,
    pub offset: i64,
    pub limit: i64,
}

/// Parameters for title-based search.
#[derive(Debug, Clone)]
pub struct SearchByTitle<'a> {
    pub query: &'a str,
    pub media_type: Option<&'a str>,
    pub offset: i64,
    pub limit: i64,
}

/// Parameters for updating size and mtime of a media item.
#[derive(Debug, Clone)]
pub struct UpdateSizeMtime {
    pub id: ItemId,
    pub size: i64,
    pub mtime: i64,
}

/// Parameters for updating a media item's path/size/mtime.
#[derive(Debug, Clone)]
pub struct UpdateMediaItem {
    pub id: ItemId,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
}

/// Parameters for resolving the next episode after a given (season,
/// episode) point within a show — MAR-025 "next up".
#[derive(Debug, Clone)]
pub struct NextEpisodeParams {
    /// The show whose episode sequence to walk.
    pub show_id: ShowId,
    /// Season number of the just-watched episode.
    pub season_number: i64,
    /// Episode number of the just-watched episode.
    pub episode_number: i64,
}

/// Parameters for linking a media item to a TV season (MAR-017).
#[derive(Debug, Clone)]
pub struct LinkToSeasonParams {
    /// The media item to link.
    pub id: ItemId,
    /// The target season (must reference a valid tv_seasons row).
    pub season_id: SeasonId,
    /// The episode number within the season.
    pub episode_number: i64,
}

/// Parameters for linking a media item to an album (MAR-018).
pub struct LinkToAlbumParams {
    /// The media item to link.
    pub id: ItemId,
    /// The target album (must reference a valid albums row).
    pub album_id: AlbumId,
    /// The track number within the album.
    pub track_number: i64,
}
