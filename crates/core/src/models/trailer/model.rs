use crate::domain::TrailerId;

/// A trailer/video link — the shared row shape of the three trailer tables
/// (`media_item_trailers` / `tv_show_trailers` / `tv_season_trailers`); only
/// the owner key column differs.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Trailer {
    pub id: TrailerId,
    /// Provider that sourced the link ("tmdb" / "tvdb").
    pub provider: String,
    /// Provider's own video/trailer id.
    pub provider_key: String,
    /// Human-readable name (e.g. "Official Trailer").
    pub name: Option<String>,
    /// Resolved playable URL (YouTube/Vimeo, etc.).
    pub url: Option<String>,
    /// Hosting site ("YouTube" / "Vimeo" / …).
    pub site: Option<String>,
    /// "Trailer" | "Clip" | "Behind the Scenes" | …
    pub kind: Option<String>,
    /// 1 when the studio marked it official.
    pub is_official: Option<i64>,
    /// Language of the trailer.
    pub language: Option<String>,
    /// Publish date (unix seconds).
    pub published_at: Option<i64>,
}
