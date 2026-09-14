use crate::domain::{AlbumId, ArtistId, GenreId, ItemId, LibraryId, PersonId, SeasonId, ShowId};
use crate::models::error::ModelError;

/// An individual media file discovered during a scan.
/// Links to a library via `library_id`.
///
/// For TV episodes, `season_id` and `episode_number` are populated.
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
    /// was found missing during a scan. Set by the scanner; never hard-deleted.
    pub missing_since: Option<i64>,
    /// `NULL` for movies/music; the TV season this episode belongs to.
    pub season_id: Option<SeasonId>,
    /// `NULL` for movies/music; the episode number within its season.
    pub episode_number: Option<i64>,
    /// `NULL` for movies/TV; the album this track belongs to.
    pub album_id: Option<AlbumId>,
    /// `NULL` for movies/TV; the track number within its album.
    pub track_number: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new media item row.
///
/// Fields are private and the only construction path is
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
    /// Start building a new media item.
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

/// Builder for [`NewMediaItem`].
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

/// Which side of the items ∪ shows union a listing row matched.
///
/// Decoded from the SQL literal each branch selects (`'item'` / `'show'`),
/// the union's one non-id column, so a new branch cannot be added without
/// teaching this enum about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResultKind {
    /// A `media_items` row (movie, episode, or music track).
    Item,
    /// A `tv_shows` row.
    Show,
}

impl ResultKind {
    /// The SQL/debug string for this kind.
    pub fn as_str(&self) -> &'static str {
        match self {
            ResultKind::Item => "item",
            ResultKind::Show => "show",
        }
    }
}

impl std::str::FromStr for ResultKind {
    type Err = ModelError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "item" => Ok(ResultKind::Item),
            "show" => Ok(ResultKind::Show),
            other => Err(ModelError::DatabaseError(format!(
                "union query returned unknown result kind: {other}"
            ))),
        }
    }
}

impl sqlx::Type<sqlx::Sqlite> for ResultKind {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for ResultKind {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let raw = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        raw.parse().map_err(|e: ModelError| e.to_string().into())
    }
}

/// One row of a listing union: which table matched and the id that matched.
///
/// The typed successor to the raw `result_kind`/`result_id` string pair — the
/// id is parsed into its newtype once, at the repository boundary, so every
/// consumer matches on the variant instead of comparing strings (ADR-024).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchMatch {
    /// A `media_items` row matched.
    Item(ItemId),
    /// A `tv_shows` row matched.
    Show(ShowId),
}

impl SearchMatch {
    /// Which side of the union this match names.
    pub fn kind(&self) -> ResultKind {
        match self {
            SearchMatch::Item(_) => ResultKind::Item,
            SearchMatch::Show(_) => ResultKind::Show,
        }
    }

    /// The matched row's id as a string — the union's raw `result_id` value.
    pub fn id(&self) -> &str {
        match self {
            SearchMatch::Item(id) => id.as_str(),
            SearchMatch::Show(id) => id.as_str(),
        }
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

/// Pagination parameters for the episodes of a single TV season.
pub struct FindBySeasonIdPaginated {
    pub season_id: SeasonId,
    pub offset: i64,
    pub limit: i64,
}

/// Pagination parameters for all episodes of a TV show.
pub struct FindByShowIdPaginated {
    pub show_id: ShowId,
    pub offset: i64,
    pub limit: i64,
}

/// Pagination parameters for the tracks of a single album.
pub struct FindByAlbumIdPaginated {
    pub album_id: AlbumId,
    pub offset: i64,
    pub limit: i64,
}

/// Pagination parameters for all tracks of an artist, across albums.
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
/// episode) point within a show.
#[derive(Debug, Clone)]
pub struct NextEpisodeParams {
    /// The show whose episode sequence to walk.
    pub show_id: ShowId,
    /// Season number of the just-watched episode.
    pub season_number: i64,
    /// Episode number of the just-watched episode.
    pub episode_number: i64,
}

/// Parameters for linking a media item to a TV season.
#[derive(Debug, Clone)]
pub struct LinkToSeasonParams {
    /// The media item to link.
    pub id: ItemId,
    /// The target season (must reference a valid tv_seasons row).
    pub season_id: SeasonId,
    /// The episode number within the season.
    pub episode_number: i64,
}

/// Parameters for linking a media item to an album.
pub struct LinkToAlbumParams {
    /// The media item to link.
    pub id: ItemId,
    /// The target album (must reference a valid albums row).
    pub album_id: AlbumId,
    /// The track number within the album.
    pub track_number: i64,
}
