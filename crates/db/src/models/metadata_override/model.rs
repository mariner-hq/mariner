use crate::models::error::ModelError;
use crate::{ItemId, MetadataOverrideId};

/// A manual override layered over provider metadata; the provider values stay
/// intact in `media_metadata`.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MetadataOverride {
    pub id: MetadataOverrideId,
    pub media_item_id: ItemId,
    pub field_name: String,
    pub override_value: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewMetadataOverride {
    pub media_item_id: ItemId,
    pub field_name: String,
    pub override_value: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct UpdateOverrideParams {
    pub media_item_id: ItemId,
    pub field_name: String,
    pub override_value: String,
}

/// The set of overridable field names. Promoting a backdrop writes an override,
/// so it survives re-enrichment and is never pruned by the image maintenance pass.
pub const OVERRIDE_FIELDS: &[&str] = &[
    "title",
    "year",
    "overview",
    "runtime",
    "poster_url",
    "backdrop_url",
];

#[derive(Debug, Clone)]
pub struct ApplyOverride {
    pub media_item_id: ItemId,
    pub field_name: String,
    pub override_value: String,
}

/// The effective metadata for a media item — provider-sourced values with
/// manual overrides layered on top, field by field.
///
/// A computed read-model built only through [`EffectiveMetadata::builder`]; an
/// empty `title` is the canonical "unnamed" marker for a nameless episode.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveMetadata {
    pub media_item_id: ItemId,
    pub title: String,
    pub year: Option<i64>,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    /// Landscape artwork — provider pass-through only; the poster remains the
    /// universal fallback.
    pub backdrop_url: Option<String>,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    /// Set when the provider match was auto-selected from ambiguous results and
    /// still needs human review; surfaces a best-effort badge rather than a
    /// broken card.
    pub needs_review: bool,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    pub content_rating: Option<String>,
    pub tagline: Option<String>,
    pub status: Option<String>,
    pub original_language: Option<String>,
    pub original_country: Option<String>,
    pub budget: Option<i64>,
    pub revenue: Option<i64>,
    pub mariner_score: Option<f64>,
    pub mariner_popularity: Option<f64>,
    /// Whether any manual overrides were applied (false = pure provider data).
    pub has_overrides: bool,
    /// Display-only localized field values (`field -> language -> value`).
    pub translations: crate::models::metadata_translation::TranslationMap,
}

impl EffectiveMetadata {
    pub fn builder() -> EffectiveMetadataBuilder {
        EffectiveMetadataBuilder::default()
    }
}

/// Builder for [`EffectiveMetadata`].
///
/// Required fields are `media_item_id` and `title`; everything else defaults to
/// `None`/`false`, mirroring a pure provider pass-through.
#[derive(Debug, Clone, Default)]
pub struct EffectiveMetadataBuilder {
    media_item_id: Option<ItemId>,
    title: Option<String>,
    year: Option<i64>,
    runtime: Option<i64>,
    overview: Option<String>,
    poster_url: Option<String>,
    backdrop_url: Option<String>,
    provider_id: Option<String>,
    provider: Option<String>,
    needs_review: bool,
    release_date: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<i64>,
    content_rating: Option<String>,
    tagline: Option<String>,
    status: Option<String>,
    original_language: Option<String>,
    original_country: Option<String>,
    budget: Option<i64>,
    revenue: Option<i64>,
    mariner_score: Option<f64>,
    mariner_popularity: Option<f64>,
    has_overrides: bool,
    translations: crate::models::metadata_translation::TranslationMap,
}

impl EffectiveMetadataBuilder {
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
    pub fn needs_review(mut self, value: bool) -> Self {
        self.needs_review = value;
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
    pub fn has_overrides(mut self, value: bool) -> Self {
        self.has_overrides = value;
        self
    }
    pub fn translations(
        mut self,
        value: crate::models::metadata_translation::TranslationMap,
    ) -> Self {
        self.translations = value;
        self
    }

    /// Build the effective metadata. A missing `media_item_id` or `title` is an
    /// error; an empty title is the legal "unnamed" marker.
    pub fn build(self) -> Result<EffectiveMetadata, ModelError> {
        let title = self
            .title
            .ok_or(ModelError::InvalidModel("missing required field: title"))?;
        // A whitespace-only title normalizes to the empty marker: the DTO maps
        // exactly "" to a null title and the client renders the localized
        // fallback, so never fail a read over a blank-ish provider name.
        let title = if title.trim().is_empty() {
            String::new()
        } else {
            title
        };
        Ok(EffectiveMetadata {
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
            needs_review: self.needs_review,
            release_date: self.release_date,
            vote_average: self.vote_average,
            vote_count: self.vote_count,
            content_rating: self.content_rating,
            tagline: self.tagline,
            status: self.status,
            original_language: self.original_language,
            original_country: self.original_country,
            budget: self.budget,
            revenue: self.revenue,
            mariner_score: self.mariner_score,
            mariner_popularity: self.mariner_popularity,
            has_overrides: self.has_overrides,
            translations: self.translations,
        })
    }
}
