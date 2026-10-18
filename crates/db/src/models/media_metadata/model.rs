use crate::models::error::ModelError;
use crate::{ItemId, MediaMetadataId};

/// Provider-sourced metadata for a media item.
/// One row per media item — original provider values are never overwritten;
/// manual edits go into `metadata_overrides`.
///
/// This is a DB row snapshot (produced by `sqlx::FromRow`), so its fields stay
/// public for reading; [`MediaMetadata::builder`] provides the canonical
/// construction path and rejects an empty title.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaMetadata {
    pub id: MediaMetadataId,
    pub media_item_id: ItemId,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    /// Landscape artwork (movies) — the poster stays the universal fallback.
    pub backdrop_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    /// Free-text content rating (e.g. "PG-13", "TV-MA") — stored verbatim.
    pub content_rating: Option<String>,
    /// Whether this metadata was auto-selected from ambiguous search results
    /// (needs human review).
    pub needs_review: bool,
    /// Movie tagline (movie-only).
    pub tagline: Option<String>,
    /// Broadcast/release status ("Released", "In Production", …).
    pub status: Option<String>,
    /// Original language (BCP 47-ish code, e.g. "en").
    pub original_language: Option<String>,
    /// Country of origin.
    pub original_country: Option<String>,
    /// Movie budget in USD (movie-only).
    pub budget: Option<i64>,
    /// Movie revenue in USD (movie-only).
    pub revenue: Option<i64>,
    /// Normalized Mariner quality score (0–100) aggregated across providers.
    pub mariner_score: Option<f64>,
    /// Normalized Mariner attention score (0–100) aggregated across providers.
    pub mariner_popularity: Option<f64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl MediaMetadata {
    /// Start building a metadata row.
    pub fn builder() -> MediaMetadataBuilder {
        MediaMetadataBuilder::default()
    }
}

/// Builder for [`MediaMetadata`].
///
/// Required fields (`id`, `media_item_id`, `title`, `created_at`, `updated_at`)
/// must be set before [`build`](Self::build) succeeds; the provider-sourced
/// optional fields default to `None`. `title` must not be empty.
#[derive(Debug, Clone, Default)]
pub struct MediaMetadataBuilder {
    id: Option<MediaMetadataId>,
    media_item_id: Option<ItemId>,
    title: Option<String>,
    year: Option<i64>,
    runtime: Option<i64>,
    overview: Option<String>,
    poster_url: Option<String>,
    backdrop_url: Option<String>,
    provider_id: Option<String>,
    provider: Option<String>,
    release_date: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<i64>,
    content_rating: Option<String>,
    needs_review: Option<bool>,
    tagline: Option<String>,
    status: Option<String>,
    original_language: Option<String>,
    original_country: Option<String>,
    budget: Option<i64>,
    revenue: Option<i64>,
    mariner_score: Option<f64>,
    mariner_popularity: Option<f64>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
}

impl MediaMetadataBuilder {
    pub fn id(mut self, value: MediaMetadataId) -> Self {
        self.id = Some(value);
        self
    }
    pub fn media_item_id(mut self, value: ItemId) -> Self {
        self.media_item_id = Some(value);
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
    pub fn runtime(mut self, value: Option<i64>) -> Self {
        self.runtime = value;
        self
    }
    pub fn overview(mut self, value: Option<String>) -> Self {
        self.overview = value;
        self
    }
    pub fn poster_url(mut self, value: Option<String>) -> Self {
        self.poster_url = value;
        self
    }
    pub fn backdrop_url(mut self, value: Option<String>) -> Self {
        self.backdrop_url = value;
        self
    }
    pub fn provider_id(mut self, value: Option<String>) -> Self {
        self.provider_id = value;
        self
    }
    pub fn provider(mut self, value: Option<String>) -> Self {
        self.provider = value;
        self
    }
    pub fn release_date(mut self, value: Option<String>) -> Self {
        self.release_date = value;
        self
    }
    pub fn vote_average(mut self, value: Option<f64>) -> Self {
        self.vote_average = value;
        self
    }
    pub fn vote_count(mut self, value: Option<i64>) -> Self {
        self.vote_count = value;
        self
    }
    pub fn content_rating(mut self, value: Option<String>) -> Self {
        self.content_rating = value;
        self
    }
    pub fn needs_review(mut self, value: bool) -> Self {
        self.needs_review = Some(value);
        self
    }
    pub fn tagline(mut self, value: Option<String>) -> Self {
        self.tagline = value;
        self
    }
    pub fn status(mut self, value: Option<String>) -> Self {
        self.status = value;
        self
    }
    pub fn original_language(mut self, value: Option<String>) -> Self {
        self.original_language = value;
        self
    }
    pub fn original_country(mut self, value: Option<String>) -> Self {
        self.original_country = value;
        self
    }
    pub fn budget(mut self, value: Option<i64>) -> Self {
        self.budget = value;
        self
    }
    pub fn revenue(mut self, value: Option<i64>) -> Self {
        self.revenue = value;
        self
    }
    pub fn mariner_score(mut self, value: Option<f64>) -> Self {
        self.mariner_score = value;
        self
    }
    pub fn mariner_popularity(mut self, value: Option<f64>) -> Self {
        self.mariner_popularity = value;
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

    /// Build the metadata row, rejecting missing required fields and an empty title.
    pub fn build(self) -> Result<MediaMetadata, ModelError> {
        let title = self
            .title
            .ok_or(ModelError::InvalidModel("missing required field: title"))?;
        if title.trim().is_empty() {
            return Err(ModelError::InvalidModel("field 'title' must not be empty"));
        }
        Ok(MediaMetadata {
            id: self
                .id
                .ok_or(ModelError::InvalidModel("missing required field: id"))?,
            media_item_id: self.media_item_id.ok_or(ModelError::InvalidModel(
                "missing required field: media_item_id",
            ))?,
            title,
            year: self.year,
            runtime: self.runtime,
            overview: self.overview,
            poster_url: self.poster_url,
            backdrop_url: self.backdrop_url,
            provider_id: self.provider_id,
            provider: self.provider,
            release_date: self.release_date,
            vote_average: self.vote_average,
            vote_count: self.vote_count,
            content_rating: self.content_rating,
            needs_review: self.needs_review.unwrap_or(false),
            tagline: self.tagline,
            status: self.status,
            original_language: self.original_language,
            original_country: self.original_country,
            budget: self.budget,
            revenue: self.revenue,
            mariner_score: self.mariner_score,
            mariner_popularity: self.mariner_popularity,
            created_at: self.created_at.ok_or(ModelError::InvalidModel(
                "missing required field: created_at",
            ))?,
            updated_at: self.updated_at.ok_or(ModelError::InvalidModel(
                "missing required field: updated_at",
            ))?,
        })
    }
}

/// Fields needed to create a new metadata row.
///
/// Fields are private and the only construction path is
/// [`NewMediaMetadata::builder`], which requires every non-optional field and
/// rejects an empty `title`. The repository layer reads fields through the
/// `pub` accessors below.
// Used by test_support (test-utils) and the api crate's tests.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
#[derive(Debug, Clone)]
pub struct NewMediaMetadata {
    media_item_id: ItemId,
    title: String,
    year: Option<i64>,
    runtime: Option<i64>,
    overview: Option<String>,
    poster_url: Option<String>,
    backdrop_url: Option<String>,
    provider_id: Option<String>,
    provider: Option<String>,
    release_date: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<i64>,
    content_rating: Option<String>,
    needs_review: bool,
    created_at: i64,
    updated_at: i64,
}

// Accessors are consumed by test_support::insert_media_metadata (test-utils)
// when binding INSERT parameters.
// Used by test_support (test-utils) and the api crate's tests.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
impl NewMediaMetadata {
    /// Start building new metadata.
    pub fn builder() -> NewMediaMetadataBuilder {
        NewMediaMetadataBuilder::default()
    }

    pub fn media_item_id(&self) -> ItemId {
        self.media_item_id.clone()
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn year(&self) -> Option<i64> {
        self.year
    }
    pub fn runtime(&self) -> Option<i64> {
        self.runtime
    }
    pub fn overview(&self) -> Option<&str> {
        self.overview.as_deref()
    }
    pub fn poster_url(&self) -> Option<&str> {
        self.poster_url.as_deref()
    }
    pub fn backdrop_url(&self) -> Option<&str> {
        self.backdrop_url.as_deref()
    }
    pub fn provider_id(&self) -> Option<&str> {
        self.provider_id.as_deref()
    }
    pub fn provider(&self) -> Option<&str> {
        self.provider.as_deref()
    }
    pub fn release_date(&self) -> Option<&str> {
        self.release_date.as_deref()
    }
    pub fn vote_average(&self) -> Option<f64> {
        self.vote_average
    }
    pub fn vote_count(&self) -> Option<i64> {
        self.vote_count
    }
    pub fn content_rating(&self) -> Option<&str> {
        self.content_rating.as_deref()
    }
    pub fn needs_review(&self) -> bool {
        self.needs_review
    }
    pub fn created_at(&self) -> i64 {
        self.created_at
    }
    pub fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

/// Builder for [`NewMediaMetadata`].
///
/// Required fields (`media_item_id`, `title`, `created_at`, `updated_at`) must
/// be set before [`build`](Self::build) succeeds; the provider-sourced optional
/// fields default to `None`. `title` must not be empty.
#[derive(Debug, Clone, Default)]
pub struct NewMediaMetadataBuilder {
    media_item_id: Option<ItemId>,
    title: Option<String>,
    year: Option<i64>,
    runtime: Option<i64>,
    overview: Option<String>,
    poster_url: Option<String>,
    backdrop_url: Option<String>,
    provider_id: Option<String>,
    provider: Option<String>,
    release_date: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<i64>,
    content_rating: Option<String>,
    needs_review: Option<bool>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
}

impl NewMediaMetadataBuilder {
    pub fn media_item_id(mut self, value: ItemId) -> Self {
        self.media_item_id = Some(value);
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
    pub fn runtime(mut self, value: Option<i64>) -> Self {
        self.runtime = value;
        self
    }
    pub fn overview(mut self, value: Option<String>) -> Self {
        self.overview = value;
        self
    }
    pub fn poster_url(mut self, value: Option<String>) -> Self {
        self.poster_url = value;
        self
    }
    pub fn backdrop_url(mut self, value: Option<String>) -> Self {
        self.backdrop_url = value;
        self
    }
    pub fn provider_id(mut self, value: Option<String>) -> Self {
        self.provider_id = value;
        self
    }
    pub fn provider(mut self, value: Option<String>) -> Self {
        self.provider = value;
        self
    }
    pub fn release_date(mut self, value: Option<String>) -> Self {
        self.release_date = value;
        self
    }
    pub fn vote_average(mut self, value: Option<f64>) -> Self {
        self.vote_average = value;
        self
    }
    pub fn vote_count(mut self, value: Option<i64>) -> Self {
        self.vote_count = value;
        self
    }
    pub fn content_rating(mut self, value: Option<String>) -> Self {
        self.content_rating = value;
        self
    }
    pub fn needs_review(mut self, value: bool) -> Self {
        self.needs_review = Some(value);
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

    /// Build the new-metadata value, rejecting missing required fields and an
    /// empty title.
    pub fn build(self) -> Result<NewMediaMetadata, ModelError> {
        let title = self
            .title
            .ok_or(ModelError::InvalidModel("missing required field: title"))?;
        if title.trim().is_empty() {
            return Err(ModelError::InvalidModel("field 'title' must not be empty"));
        }
        Ok(NewMediaMetadata {
            media_item_id: self.media_item_id.ok_or(ModelError::InvalidModel(
                "missing required field: media_item_id",
            ))?,
            title,
            year: self.year,
            runtime: self.runtime,
            overview: self.overview,
            poster_url: self.poster_url,
            backdrop_url: self.backdrop_url,
            provider_id: self.provider_id,
            provider: self.provider,
            release_date: self.release_date,
            vote_average: self.vote_average,
            vote_count: self.vote_count,
            content_rating: self.content_rating,
            needs_review: self.needs_review.unwrap_or(false),
            created_at: self.created_at.ok_or(ModelError::InvalidModel(
                "missing required field: created_at",
            ))?,
            updated_at: self.updated_at.ok_or(ModelError::InvalidModel(
                "missing required field: updated_at",
            ))?,
        })
    }
}

/// Fields that can be updated on an existing metadata row.
#[derive(Debug, Clone)]
pub struct UpdateMediaMetadata {
    pub media_item_id: ItemId,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    /// Free-text content rating (e.g. "PG-13", "TV-MA") — stored verbatim.
    pub content_rating: Option<String>,
    /// Whether auto-selected from ambiguous search.
    pub needs_review: bool,
}

/// Parameters for upserting provider-sourced metadata.
#[derive(Clone)]
pub struct UpsertMetadata<'a> {
    pub media_item_id: ItemId,
    pub metadata: &'a mariner_types::providers::ProviderMetadata,
    /// Whether the match was auto-resolved from ambiguous results.
    pub needs_review: bool,
}
