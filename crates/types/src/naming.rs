//! Filename-parsing interchange types.

/// The parsed result of a media filename.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedFilename {
    /// The extracted title / show name, cleaned of artifacts.
    pub title: String,
    pub year: Option<i64>,
    pub season: Option<i64>,
    /// TV episode numbers; one element per episode of a multi-episode file
    /// (empty for movies and music).
    pub episodes: Vec<i64>,
    /// Album hint from path structure; movies and TV leave it `None`.
    pub album_hint: Option<String>,
    pub artist_hint: Option<String>,
    pub track_number: Option<i64>,
}
