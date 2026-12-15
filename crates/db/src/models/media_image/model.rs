use crate::ImageId;

/// A cached-image row for the maintenance sweep: `subject_id` + `kind` are
/// needed to reconstruct the deterministic cache path.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct CachedImageRow {
    pub id: ImageId,
    pub subject_id: String,
    pub kind: String,
    pub provider: String,
    pub cached_at: Option<i64>,
    pub cached_size: Option<i64>,
}

/// An artwork/image variant — the shared row shape of all image tables; only
/// the subject key column differs. `cached_at`/`cached_size`/`content_type`
/// describe the derived file at `{images.cache_dir}/{subject_id}/{kind}`; the
/// URL is the source of truth and the cache is derived from it.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaImage {
    pub id: ImageId,
    /// Image kind ("poster" | "backdrop" | "still" | …).
    pub kind: String,
    pub provider: String,
    /// Origin URL (source of truth — the cache is derived from it).
    pub url: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub language: Option<String>,
    /// Provider artwork score (TVDb) — drives best-of-kind selection.
    pub score: Option<f64>,
    pub sort: Option<i64>,
    /// Content-type of the cached file, filled on first cache write.
    pub content_type: Option<String>,
    pub cached_at: Option<i64>,
    pub cached_size: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}
