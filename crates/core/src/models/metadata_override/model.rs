use crate::domain::ItemId;

/// A manual override layered on top of provider-sourced metadata.
/// This preserves the original provider values (in `media_metadata`) intact.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MetadataOverride {
    pub id: i64,
    pub media_item_id: ItemId,
    pub field_name: String,
    pub override_value: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new metadata override row.
#[derive(Debug, Clone)]
pub struct NewMetadataOverride {
    pub media_item_id: ItemId,
    pub field_name: String,
    pub override_value: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Parameters for updating a metadata override value.
#[derive(Debug, Clone)]
pub struct UpdateOverrideParams {
    pub media_item_id: ItemId,
    pub field_name: String,
    pub override_value: String,
}

/// The set of valid field names for manual metadata overrides.
pub const OVERRIDE_FIELDS: &[&str] = &["title", "year", "overview", "runtime", "poster_url"];

/// Parameters for applying a metadata override.
#[derive(Debug, Clone)]
pub struct ApplyOverride {
    pub media_item_id: ItemId,
    pub field_name: String,
    pub override_value: String,
}

/// The effective metadata for a media item — provider-sourced values with
/// manual overrides layered on top, field by field.
///
/// Only the 5 supported override fields (`title`, `year`, `runtime`, `overview`,
/// `poster_url`) can differ from the provider values. All other fields pass
/// through unchanged.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveMetadata {
    /// The media item this metadata belongs to.
    pub media_item_id: ItemId,
    /// Overridable: effective title (provider or overridden).
    pub title: String,
    /// Overridable: effective year (provider or overridden).
    pub year: Option<i64>,
    /// Overridable: effective runtime in minutes (provider or overridden).
    pub runtime: Option<i64>,
    /// Overridable: effective overview (provider or overridden).
    pub overview: Option<String>,
    /// Overridable: effective poster URL (provider or overridden).
    pub poster_url: Option<String>,
    /// Non-overridable: the external provider's item ID.
    pub provider_id: Option<String>,
    /// Non-overridable: the provider name (e.g. "tmdb", "tvdb").
    pub provider: Option<String>,
    /// Non-overridable: release date from provider.
    pub release_date: Option<String>,
    /// Non-overridable: average vote score from provider.
    pub vote_average: Option<f64>,
    /// Non-overridable: vote count from provider.
    pub vote_count: Option<i64>,
    /// Whether any manual overrides were applied (true) or the result is pure
    /// provider data (false).
    pub has_overrides: bool,
}
