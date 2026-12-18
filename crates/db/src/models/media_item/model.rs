use crate::models::error::ModelError;
use crate::{AlbumId, ArtistId, GenreId, ItemId, LibraryId, PersonId, SeasonId, ShowId};

/// An individual media file discovered during a scan. TV episodes carry
/// `season_id`/`episode_number`; movies and music keep both NULL, enforced by a
/// partial unique index on `(season_id, episode_number)`.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItem {
    pub id: ItemId,
    pub library_id: LibraryId,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    /// `NULL` if the file is present on disk; a Unix timestamp if the file was
    /// found missing during a scan. Set by the scanner; never hard-deleted.
    pub missing_since: Option<i64>,
    pub season_id: Option<SeasonId>,
    pub episode_number: Option<i64>,
    pub album_id: Option<AlbumId>,
    pub track_number: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new media item row. Private fields force the
/// builder, which requires every non-optional field and rejects an empty path.
#[derive(Debug, Clone)]
pub struct NewMediaItem {
    library_id: LibraryId,
    path: String,
    size: i64,
    mtime: i64,
    /// Unix filesystem device id (NULL when unavailable).
    device_id: Option<i64>,
    /// Unix inode number within `device_id` (NULL when unavailable).
    inode: Option<i64>,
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
    pub fn library_id(&self) -> LibraryId {
        self.library_id.clone()
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn size(&self) -> i64 {
        self.size
    }
    pub fn mtime(&self) -> i64 {
        self.mtime
    }
    pub fn device_id(&self) -> Option<i64> {
        self.device_id
    }
    pub fn inode(&self) -> Option<i64> {
        self.inode
    }
    pub fn season_id(&self) -> Option<SeasonId> {
        self.season_id.clone()
    }
    pub fn episode_number(&self) -> Option<i64> {
        self.episode_number
    }
    pub fn album_id(&self) -> Option<AlbumId> {
        self.album_id.clone()
    }
    pub fn track_number(&self) -> Option<i64> {
        self.track_number
    }
    pub fn created_at(&self) -> i64 {
        self.created_at
    }
    pub fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

/// Builder for [`NewMediaItem`]; every non-optional field must be set before
/// `build`, while the TV/music linkage fields default to `None`.
#[derive(Debug, Clone, Default)]
pub struct NewMediaItemBuilder {
    library_id: Option<LibraryId>,
    path: Option<String>,
    size: Option<i64>,
    mtime: Option<i64>,
    device_id: Option<i64>,
    inode: Option<i64>,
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
    pub fn device_id(mut self, value: Option<i64>) -> Self {
        self.device_id = value;
        self
    }
    pub fn inode(mut self, value: Option<i64>) -> Self {
        self.inode = value;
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
            device_id: self.device_id,
            inode: self.inode,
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

/// Which side of the items ∪ shows union a listing row matched, decoded from
/// the SQL literal each branch selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultKind {
    Item,
    Show,
}

impl ResultKind {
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

/// One row of a listing union: which table matched and the id that matched,
/// with the id parsed into its newtype once at the repository boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchMatch {
    Item(ItemId),
    Show(ShowId),
}

impl SearchMatch {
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

/// A media item joined with its library data; flat for `sqlx::FromRow`.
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

/// The scanner's preload row — just the fields needed to detect changes,
/// relink renamed/moved files, and detect present episode-slot occupancy.
#[derive(Debug, Clone)]
pub struct ScanPreload {
    pub id: ItemId,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub missing_since: Option<i64>,
    pub season_id: Option<SeasonId>,
    pub episode_number: Option<i64>,
    pub device_id: Option<i64>,
    pub inode: Option<i64>,
}

/// A file-level row candidate for rename/move relinking (current or another
/// same-type library).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RelinkCandidate {
    pub id: ItemId,
    pub library_id: LibraryId,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub missing_since: Option<i64>,
    pub season_id: Option<SeasonId>,
    pub episode_number: Option<i64>,
    pub device_id: Option<i64>,
    pub inode: Option<i64>,
}

/// Fields updated when a missing row is relinked onto a file at a new path.
#[derive(Debug, Clone)]
pub struct RelinkMediaItem {
    pub id: ItemId,
    pub library_id: LibraryId,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub device_id: Option<i64>,
    pub inode: Option<i64>,
    pub season_id: Option<SeasonId>,
    pub episode_number: Option<i64>,
    pub updated_at: i64,
}

/// Fields refreshed for an existing present row during a scan.
#[derive(Debug, Clone)]
pub struct ScanItemUpdate {
    pub id: ItemId,
    pub size: i64,
    pub mtime: i64,
    pub device_id: Option<i64>,
    pub inode: Option<i64>,
    pub season_id: Option<SeasonId>,
    pub episode_number: Option<i64>,
}

/// One row actually inserted by a batched insert (ignored rows are absent).
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct InsertedMediaItem {
    pub id: ItemId,
    pub path: String,
}

/// One scan-derived present-file episode collision to persist.
#[derive(Debug, Clone)]
pub struct NewScanCollision {
    pub library_id: LibraryId,
    pub winner_item_id: ItemId,
    pub loser_path: String,
    pub season_id: SeasonId,
    pub episode_number: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Persisted collision row joined with the winner/show display fields.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ScanCollisionView {
    pub library_id: LibraryId,
    pub winner_item_id: ItemId,
    pub winner_path: String,
    pub loser_path: String,
    pub show_title: Option<String>,
    pub season_number: Option<i64>,
    pub episode_number: i64,
}

#[derive(Debug, Clone)]
pub struct FindByGenrePaginated {
    pub genre_id: GenreId,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Debug, Clone)]
pub struct FindByPersonPaginated {
    pub person_id: PersonId,
    pub offset: i64,
    pub limit: i64,
}

pub struct FindBySeasonIdPaginated {
    pub season_id: SeasonId,
    pub offset: i64,
    pub limit: i64,
}

pub struct FindByShowIdPaginated {
    pub show_id: ShowId,
    pub offset: i64,
    pub limit: i64,
}

pub struct FindByAlbumIdPaginated {
    pub album_id: AlbumId,
    pub offset: i64,
    pub limit: i64,
}

pub struct FindByArtistIdPaginated {
    pub artist_id: ArtistId,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Debug, Clone)]
pub struct SearchByTitle<'a> {
    pub query: &'a str,
    pub media_type: Option<&'a str>,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Debug, Clone)]
pub struct UpdateSizeMtime {
    pub id: ItemId,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Debug, Clone)]
pub struct UpdateMediaItem {
    pub id: ItemId,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Debug, Clone)]
pub struct NextEpisodeParams {
    pub show_id: ShowId,
    /// Season and episode number of the just-watched episode.
    pub season_number: i64,
    pub episode_number: i64,
}

/// `season_id` must reference a valid `tv_seasons` row.
#[derive(Debug, Clone)]
pub struct LinkToSeasonParams {
    pub id: ItemId,
    pub season_id: SeasonId,
    pub episode_number: i64,
}

pub struct LinkToAlbumParams {
    pub id: ItemId,
    /// Must reference a valid `albums` row.
    pub album_id: AlbumId,
    pub track_number: i64,
}
