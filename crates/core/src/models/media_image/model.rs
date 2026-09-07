use crate::domain::ImageId;

/// A cached-image row for the maintenance sweep — subject + kind are needed to
/// reconstruct the deterministic cache path, so this read-only projection
/// carries them (the full [`MediaImage`] snapshot is subject-agnostic).
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct CachedImageRow {
    pub id: ImageId,
    pub subject_id: String,
    pub kind: String,
    pub cached_at: Option<i64>,
    pub cached_size: Option<i64>,
}

/// An artwork/image variant — the shared row shape of the three image tables
/// (`media_item_images` / `tv_show_images` / `tv_season_images`); only the
/// subject key column differs (the ADR-067 trailer precedent).
///
/// The row is both the variant record (origin URL, dimensions, language,
/// provider score) and the cache index: `cached_at`/`cached_size`/
/// `content_type` describe the derived file at the deterministic path
/// `{images.cache_dir}/{subject_id}/{kind}` (ADR-068 — cache is derived data;
/// the URL is the source of truth).
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaImage {
    pub id: ImageId,
    /// Image kind ("poster" | "backdrop" | "still" | …).
    pub kind: String,
    /// Provider that sourced the artwork ("tmdb" / "tvdb" / "nfo" / …).
    pub provider: String,
    /// Origin URL (source of truth — the cache is derived from it).
    pub url: String,
    /// Width in pixels, when the provider reports it.
    pub width: Option<i64>,
    /// Height in pixels, when the provider reports it.
    pub height: Option<i64>,
    /// Language of the artwork, if scoped.
    pub language: Option<String>,
    /// Provider artwork score (TVDb) — drives best-of-kind selection.
    pub score: Option<f64>,
    /// Display order within its kind.
    pub sort: Option<i64>,
    /// Content-type of the cached file (filled on first cache write).
    pub content_type: Option<String>,
    /// Cache write timestamp (NULL until cached).
    pub cached_at: Option<i64>,
    /// Cached file size in bytes (NULL until cached).
    pub cached_size: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}
