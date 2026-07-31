use crate::domain::{AlbumId, GenreId, ItemId, LibraryId, PersonId, SeasonId};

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
#[derive(Debug, Clone)]
pub struct NewMediaItem {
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

/// Parameters for paginated media item queries.
#[derive(Debug, Clone)]
pub struct FindPaginated {
    pub library_id: LibraryId,
    pub offset: i64,
    pub limit: i64,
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
