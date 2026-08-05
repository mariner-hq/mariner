//! Data types for smart playlists (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).
//!
//! MAR-026: a smart playlist is a saved query — a name, a flat AND-combined
//! list of `{field, operator, value}` rule clauses, and a result-level sort
//! order. Rules are evaluated against the current DB state on every read
//! (never materialized).

use crate::domain::{SmartPlaylistId, UserId};
use crate::models::error::ModelError;
use sqlx::types::Json;
use sqlx::FromRow;

/// A user-owned smart playlist (rule-based, evaluated at read time).
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct SmartPlaylist {
    pub id: SmartPlaylistId,
    pub owner_user_id: UserId,
    pub name: String,
    /// Raw rule JSON (`[{"field": ..., "operator": ..., "value": ...}, ...]`).
    ///
    /// Stored as a JSON text blob and decoded to a value here so the DTO
    /// boundary is infallible; the service re-parses it into typed
    /// [`SmartPlaylistRule`]s when evaluating. `json_valid(rules)` is enforced
    /// at the schema level.
    pub rules: Json<serde_json::Value>,
    /// Result-level ordering as a bare enum string (e.g. `"rating_desc"`);
    /// `NULL` means the default ([`SmartPlaylistSort::default`]).
    pub sort_order: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new smart playlist row.
///
/// ADR-026: fields are private and the only construction path is
/// [`NewSmartPlaylist::builder`], which requires every non-optional field and
/// rejects an empty `name`. The repository layer reads fields through the
/// `pub(crate)` accessors below.
#[derive(Debug, Clone)]
pub struct NewSmartPlaylist {
    owner_user_id: UserId,
    name: String,
    rules: Json<serde_json::Value>,
    sort_order: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl NewSmartPlaylist {
    /// Start building a new smart playlist (ADR-026).
    pub fn builder() -> NewSmartPlaylistBuilder {
        NewSmartPlaylistBuilder::default()
    }

    // Accessors used by the repository layer when binding INSERT parameters.
    pub(crate) fn owner_user_id(&self) -> UserId {
        self.owner_user_id.clone()
    }
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
    pub(crate) fn rules(&self) -> &Json<serde_json::Value> {
        &self.rules
    }
    pub(crate) fn sort_order(&self) -> Option<&str> {
        self.sort_order.as_deref()
    }
    pub(crate) fn created_at(&self) -> i64 {
        self.created_at
    }
    pub(crate) fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

/// Builder for [`NewSmartPlaylist`] (ADR-026).
#[derive(Debug, Clone, Default)]
pub struct NewSmartPlaylistBuilder {
    owner_user_id: Option<UserId>,
    name: Option<String>,
    rules: Option<Json<serde_json::Value>>,
    sort_order: Option<String>,
    created_at: Option<i64>,
    updated_at: Option<i64>,
}

impl NewSmartPlaylistBuilder {
    pub fn owner_user_id(mut self, value: UserId) -> Self {
        self.owner_user_id = Some(value);
        self
    }
    pub fn name(mut self, value: impl Into<String>) -> Self {
        self.name = Some(value.into());
        self
    }
    pub fn rules(mut self, value: serde_json::Value) -> Self {
        self.rules = Some(Json(value));
        self
    }
    pub fn sort_order(mut self, value: Option<String>) -> Self {
        self.sort_order = value;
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

    /// Build the smart playlist, rejecting missing fields and an empty name.
    pub fn build(self) -> Result<NewSmartPlaylist, ModelError> {
        let name = self
            .name
            .ok_or(ModelError::InvalidModel("missing required field: name"))?;
        if name.trim().is_empty() {
            return Err(ModelError::InvalidModel("field 'name' must not be empty"));
        }
        Ok(NewSmartPlaylist {
            owner_user_id: self.owner_user_id.ok_or(ModelError::InvalidModel(
                "missing required field: owner_user_id",
            ))?,
            name,
            rules: self
                .rules
                .ok_or(ModelError::InvalidModel("missing required field: rules"))?,
            sort_order: self.sort_order,
            created_at: self.created_at.ok_or(ModelError::InvalidModel(
                "missing required field: created_at",
            ))?,
            updated_at: self.updated_at.ok_or(ModelError::InvalidModel(
                "missing required field: updated_at",
            ))?,
        })
    }
}

// ---------------------------------------------------------------------------
// Rule schema — the saved-query contract (MAR-026)
// ---------------------------------------------------------------------------
//
// A rule serializes to `{"field": <tag>, "operator": ..., "value": ...}`.
// Serde's internal tagging makes an unknown `field` a deserialization error —
// that is the create-time rejection of unknown rule fields (the acceptance
// criterion): invalid rule JSON never reaches the DB, so read-time evaluation
// only ever sees rules this module knows how to turn into SQL.

/// A single rule clause. Clauses combine with implicit AND.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "field", rename_all = "snake_case")]
pub enum SmartPlaylistRule {
    /// Genre membership — item has any of the listed genre names (OR within
    /// the array, AND across rules). Matches against the lowercase genre
    /// names stored per MAR-024.
    Genre {
        operator: GenreOperator,
        value: Vec<String>,
    },
    /// Release-year comparison against `media_metadata.year`.
    /// Items without a year (NULL) never match — stated MAR-026 decision.
    Year {
        operator: ComparisonOperator,
        value: i64,
    },
    /// Rating comparison against `media_metadata.vote_average`.
    /// Items without a rating (NULL) never match — stated MAR-026 decision.
    Rating {
        operator: ComparisonOperator,
        value: f64,
    },
    /// Added within the last N days — a sliding window evaluated against the
    /// read-time clock (`media_items.created_at`), never a fixed date.
    AddedWithinDays { value: i64 },
    /// Watched state for the playlist owner: `true` = playback completed
    /// (`playback_state.completed = 1`); `false` = not completed (includes
    /// partial progress and never-started items). MAR-025 semantics.
    Watched { value: bool },
    /// Library-type equality against `libraries.type`.
    LibraryType {
        operator: EqualityOperator,
        value: String,
    },
    /// Title substring match (`mm.title LIKE '%value%'`) — the MAR-015
    /// LIKE-infrastructure reuse, no FTS5.
    Title { value: String },
}

/// Multi-value genre operators (AND-only combination is at the rule level).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenreOperator {
    In,
    NotIn,
}

/// Comparison operators for numeric fields (year, rating).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonOperator {
    Eq,
    Gt,
    Gte,
    Lt,
    Lte,
}

/// Equality operators for string fields (library type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqualityOperator {
    Eq,
    NotEq,
}

// ---------------------------------------------------------------------------
// Result-level sort order
// ---------------------------------------------------------------------------

/// How the evaluated result set is ordered. Stored as a bare string
/// (`SmartPlaylistSort::as_str`) in `smart_playlists.sort_order`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartPlaylistSort {
    #[default]
    AddedDesc,
    AddedAsc,
    RatingDesc,
    RatingAsc,
    YearDesc,
    YearAsc,
    TitleAsc,
}

impl SmartPlaylistSort {
    /// The canonical stored string form of this sort order.
    pub fn as_str(self) -> &'static str {
        match self {
            SmartPlaylistSort::AddedDesc => "added_desc",
            SmartPlaylistSort::AddedAsc => "added_asc",
            SmartPlaylistSort::RatingDesc => "rating_desc",
            SmartPlaylistSort::RatingAsc => "rating_asc",
            SmartPlaylistSort::YearDesc => "year_desc",
            SmartPlaylistSort::YearAsc => "year_asc",
            SmartPlaylistSort::TitleAsc => "title_asc",
        }
    }

    /// Parse the stored string form. Returns `None` for unknown values.
    pub fn from_stored_str(s: &str) -> Option<Self> {
        match s {
            "added_desc" => Some(SmartPlaylistSort::AddedDesc),
            "added_asc" => Some(SmartPlaylistSort::AddedAsc),
            "rating_desc" => Some(SmartPlaylistSort::RatingDesc),
            "rating_asc" => Some(SmartPlaylistSort::RatingAsc),
            "year_desc" => Some(SmartPlaylistSort::YearDesc),
            "year_asc" => Some(SmartPlaylistSort::YearAsc),
            "title_asc" => Some(SmartPlaylistSort::TitleAsc),
            _ => None,
        }
    }
}
