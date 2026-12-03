//! Data types for artists.

use crate::ArtistId;
use crate::models::error::ModelError;

/// A music artist. Artists are global (no `library_id`) and can appear in
/// multiple libraries; populated by the enrichment pipeline, not the scanner.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Artist {
    pub id: ArtistId,
    pub name: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields are private; [`NewArtist::builder`] is the only construction path and
/// requires every non-optional field.
// Used by test_support (test-utils) and the api crate's tests.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
#[derive(Debug, Clone)]
pub struct NewArtist {
    name: String,
    provider_id: Option<String>,
    provider: Option<String>,
    created_at: i64,
    updated_at: i64,
}

// Used by test_support (test-utils) and the api crate's tests.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
impl NewArtist {
    /// Start building a new artist.
    pub fn builder() -> NewArtistBuilder {
        NewArtistBuilder::default()
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn provider_id(&self) -> Option<&str> {
        self.provider_id.as_deref()
    }
    pub fn provider(&self) -> Option<&str> {
        self.provider.as_deref()
    }
    pub fn created_at(&self) -> i64 {
        self.created_at
    }
    pub fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

/// The non-optional fields (`name`, `created_at`, `updated_at`) must all be
/// set, and `name` must not be empty.
#[derive(Debug, Clone, Default)]
pub struct NewArtistBuilder {
    name: Option<String>,
    provider_id: Option<String>,
    provider: Option<String>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
}

impl NewArtistBuilder {
    pub fn name(mut self, value: impl Into<String>) -> Self {
        self.name = Some(value.into());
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
    pub fn created_at(mut self, value: i64) -> Self {
        self.created_at = Some(value);
        self
    }
    pub fn updated_at(mut self, value: i64) -> Self {
        self.updated_at = Some(value);
        self
    }

    pub fn build(self) -> Result<NewArtist, ModelError> {
        let name = self
            .name
            .ok_or(ModelError::InvalidModel("missing required field: name"))?;
        if name.trim().is_empty() {
            return Err(ModelError::InvalidModel("field 'name' must not be empty"));
        }
        Ok(NewArtist {
            name,
            provider_id: self.provider_id,
            provider: self.provider,
            created_at: self.created_at.ok_or(ModelError::InvalidModel(
                "missing required field: created_at",
            ))?,
            updated_at: self.updated_at.ok_or(ModelError::InvalidModel(
                "missing required field: updated_at",
            ))?,
        })
    }
}
