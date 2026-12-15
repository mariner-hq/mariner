//! Refresh state row: the last successful provider refresh and the retry
//! budget for one matched movie or show.

use crate::models::error::ModelError;

/// The kind of matched entity a refresh-state row tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(rename_all = "lowercase")]
pub enum RefreshEntityType {
    Movie,
    Show,
}

impl RefreshEntityType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Show => "show",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, ModelError> {
        match value {
            "movie" => Ok(Self::Movie),
            "show" => Ok(Self::Show),
            other => Err(ModelError::InvalidFieldValue {
                field_name: "entity_type".to_owned(),
                message: format!("unknown refresh entity type: {other}"),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MetadataRefreshState {
    pub entity_type: RefreshEntityType,
    pub entity_id: String,
    pub provider: String,
    pub provider_key: String,
    pub last_success_at: Option<i64>,
    pub last_attempt_at: Option<i64>,
    /// Consecutive failures for the current provider/provider_key.
    pub attempt_count: i64,
    pub last_error: Option<String>,
    pub next_attempt_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One matched entity whose stored provider metadata is due for refresh.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct DueRefreshTarget {
    pub entity_id: String,
    pub library_id: String,
    pub provider: String,
    pub provider_key: String,
    /// Media file path for a movie (empty for shows); lets refresh skip a
    /// sidecar NFO edit before calling the provider.
    pub path: String,
}

/// Aggregate refresh-state counts for one provider.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct RefreshProviderStats {
    pub provider: String,
    pub tracked: i64,
    pub failed: i64,
    pub oldest_refreshed_at: Option<i64>,
    pub newest_refreshed_at: Option<i64>,
}
