//! Filename-parsing interchange types.

/// The parsed result of a media filename.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedFilename {
    /// The extracted title / show name, cleaned of artifacts.
    pub title: String,
    /// Release year, if extractable.
    pub year: Option<i64>,
    /// TV season number (None for movies/music).
    pub season: Option<i64>,
    /// TV episode numbers (None for movies/music; single-element vec
    /// for one episode, multi-element for multi-episode files).
    pub episodes: Vec<i64>,
    /// Album hint from path structure (None for movies/TV).
    pub album_hint: Option<String>,
    /// Artist hint from path structure.
    pub artist_hint: Option<String>,
    /// Track number, if extractable.
    pub track_number: Option<i64>,
}
