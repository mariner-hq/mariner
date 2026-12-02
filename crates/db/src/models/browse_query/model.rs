//! Browse query model — the compound filter + multi-key sort vocabulary.
//!
//! A query names a [`BrowseScope`] (which universe of entries), an optional
//! [`FilterNode`] tree, and an ordered list of [`SortKey`]s. The repository
//! compiles the whole thing into one items ∪ shows statement, so a listing and
//! its total can never drift apart. Smart playlists reuse the same types as
//! their stored rule shape.
//!
//! The default scope is deliberately narrow (content + library + person
//! dimensions); richer film-metadata and viewer-state dimensions layer on
//! without changing the wire shape.

use super::cursor::BrowseCursor;
use crate::{CollectionId, GenreId, LibraryId, PersonId};
use serde::{Deserialize, Serialize};

use crate::models::ModelError;
use crate::models::provider_score::ScoreMetric;

pub fn expect_text_list(
    operator: FilterOperator,
    value: &FilterValue,
) -> Result<&[String], ModelError> {
    match value {
        FilterValue::TextList(values) => Ok(values),
        _ => Err(ModelError::InvalidModel(match operator {
            FilterOperator::In | FilterOperator::NotIn => "this filter expects a list value",
            _ => "this filter expects a scalar value",
        })),
    }
}

pub fn expect_text(value: &FilterValue) -> Result<&str, ModelError> {
    match value {
        FilterValue::Text(text) => Ok(text),
        _ => Err(ModelError::InvalidModel("this filter expects a text value")),
    }
}

pub fn expect_number(value: &FilterValue) -> Result<i64, ModelError> {
    match value {
        FilterValue::Number(number) => Ok(*number),
        _ => Err(ModelError::InvalidModel(
            "this filter expects a numeric value",
        )),
    }
}

pub fn expect_bool(value: &FilterValue) -> Result<bool, ModelError> {
    match value {
        FilterValue::Bool(flag) => Ok(*flag),
        _ => Err(ModelError::InvalidModel(
            "this filter expects a boolean value",
        )),
    }
}

/// Which universe of entries a query lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowseScope {
    /// Every entry in one library — items for a movie/music library, shows for
    /// a TV library (the union yields whichever the library holds).
    Library(LibraryId),
    /// Entries tagged with a genre (shows roll up from their episodes).
    Genre(GenreId),
    /// Entries a person is credited on, cast or crew.
    Person(PersonId),
    /// Entries in a manual collection.
    Collection(CollectionId),
    /// The viewer's favorited media items — the flat, file-level list.
    Favorites,
    /// Every entry the viewer may see.
    All,
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    Asc,
    Desc,
}

/// A field the result set can be ordered by. Each branch (item/show) maps the
/// field to its own expression in the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
    /// Effective title.
    Title,
    /// Date the file entered the library.
    Added,
    /// Date the metadata was last refreshed.
    Updated,
    /// Release year.
    Year,
    /// Release / first-air date (unix seconds).
    ReleaseDate,
    /// Provider rating.
    Rating,
    /// Normalized Mariner attention score (0–100) — the `popularity`/
    /// `mariner_popularity` tokens both resolve here.
    MarinerPopularity,
    /// Normalized Mariner quality score (0–100).
    MarinerScore,
    /// Runtime in minutes (shows: average episode runtime).
    Runtime,
    /// On-disk size (shows: sum of their episodes).
    Size,
    /// Number of episodes (shows only; items are 0).
    EpisodeCount,
    /// Number of seasons (shows only; items are 0).
    SeasonCount,
    /// Next air date (shows only).
    NextAirDate,
}

impl SortField {
    /// True when a single-key sort on this field can be served by keyset
    /// pagination.
    ///
    /// Every field maps to a row-local expression (a column or a `COALESCE`
    /// over one) except the per-show aggregate sorts — `size` (a `SUM`
    /// subquery), `episode_count` and `season_count` — where a keyset
    /// predicate would re-evaluate the correlated subquery for every candidate
    /// row. Those sorts page with `OFFSET` instead.
    pub fn supports_keyset(self) -> bool {
        !matches!(
            self,
            SortField::Size | SortField::EpisodeCount | SortField::SeasonCount
        )
    }

    /// True when the field's sort expression can never be SQL NULL on either
    /// branch.
    ///
    /// Used to skip the trailing-NULL machinery: `sort_0 IS NULL` is always
    /// false for these fields, and leaving the term out keeps a keyset branch
    /// index-ordered instead of forcing a sorter. `Updated` is deliberately not
    /// in this set: an item rescued by a title override can be visible without
    /// a `media_metadata` row, so `mm.updated_at` is NULL for it.
    pub fn is_non_nullable(self) -> bool {
        matches!(self, SortField::Title | SortField::Added)
    }

    /// True when the sort expression yields a numeric SQLite value
    /// (`INTEGER` or `REAL`) rather than `TEXT`.
    ///
    /// Drives cursor value-type validation: a cursor minted for a numeric sort
    /// must carry a number, never a string.
    pub fn is_numeric(self) -> bool {
        // Exhaustive on purpose: a new sort field must choose its cursor value
        // type explicitly rather than inheriting "numeric" by accident. The
        // matching SQL expression lives in `repo::sort_expr`; every branch
        // there is numeric except the two Title branches.
        match self {
            SortField::Title => false,
            SortField::Added
            | SortField::Updated
            | SortField::Year
            | SortField::ReleaseDate
            | SortField::Rating
            | SortField::MarinerPopularity
            | SortField::MarinerScore
            | SortField::Runtime
            | SortField::Size
            | SortField::EpisodeCount
            | SortField::SeasonCount
            | SortField::NextAirDate => true,
        }
    }
}

/// One ordered sort key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortKey {
    pub field: SortField,
    pub direction: SortDirection,
}

/// How a [`FilterNode::Group`]'s children combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conjunction {
    And,
    Or,
}

/// A node in the filter tree — a single clause or a nested group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FilterNode {
    /// One `{field, operator, value}` predicate.
    Clause {
        field: FilterField,
        operator: FilterOperator,
        value: FilterValue,
    },
    /// A nested AND/OR group.
    Group {
        conjunction: Conjunction,
        children: Vec<FilterNode>,
    },
}

/// A filterable field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterField {
    /// Effective title, case-insensitive substring.
    Title,
    /// Library type — movie / tv / music / other.
    Kind,
    /// Genre membership by genre id.
    Genre,
    /// Release year.
    Year,
    /// Provider rating.
    Rating,
    /// Runtime in minutes.
    Runtime,
    /// Date added to the library (unix seconds).
    Added,
    /// Added within the last N days — a sliding window against the request
    /// clock, so a saved smart playlist never goes stale.
    AddedWithinDays,
    /// Release / first-air date (unix seconds).
    ReleaseDate,
    /// Content rating string (G, PG-13, TV-MA, …).
    ContentRating,
    /// Library membership by library id.
    Library,
    /// A person credited cast or crew, by person id.
    Person,
    /// Watched state for the requesting viewer (completed playback).
    Watched,
    /// A production company name (case-insensitive substring).
    Company,
    /// A TV show's original network (case-insensitive substring).
    Network,
    /// Original language code (e.g. `en`).
    OriginalLanguage,
    /// Country of origin.
    Country,
    /// Normalized Mariner quality score (0–100).
    MarinerScore,
    /// A specific provider's score metric, filtered by its normalized 0–100
    /// value (e.g. a Rotten Tomatoes critic score). The provider/metric pair
    /// lives in the clause's [`FilterValue::ProviderScore`].
    ProviderScore,
}

/// A comparison operator. Which operators a field accepts is validated at the
/// repository boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOperator {
    Eq,
    NotEq,
    Gt,
    Gte,
    Lt,
    Lte,
    /// Any-of, for multi-valued fields.
    In,
    /// None-of, for multi-valued fields.
    NotIn,
    /// Case-insensitive substring, for text fields.
    Contains,
}

/// A typed filter value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum FilterValue {
    Text(String),
    Number(i64),
    Float(f64),
    Bool(bool),
    TextList(Vec<String>),
    /// A per-provider score threshold: the provider's native metric normalized
    /// to 0–100. Only valid on [`FilterField::ProviderScore`].
    ProviderScore {
        provider: String,
        metric: ScoreMetric,
        threshold: f64,
    },
}

impl FilterNode {
    /// A single clause node — the common case for live browsing.
    pub fn clause(field: FilterField, operator: FilterOperator, value: FilterValue) -> Self {
        FilterNode::Clause {
            field,
            operator,
            value,
        }
    }
}

/// One page request against a [`BrowseScope`].
#[derive(Debug, Clone, PartialEq)]
pub struct BrowseQuery {
    pub scope: BrowseScope,
    pub filter: Option<FilterNode>,
    /// Ordered sort keys — primary first. An empty list means title ascending.
    pub sorts: Vec<SortKey>,
    /// Rows to skip. Used only when [`Self::cursor`] is `None` (cursor
    /// pagination takes precedence).
    pub offset: i64,
    pub limit: i64,
    /// Opaque keyset position from a previous page's `next_cursor`. When set,
    /// the repository seeks past that row instead of offsetting, and `offset`
    /// is ignored.
    pub cursor: Option<BrowseCursor>,
}

impl BrowseQuery {
    /// Build a page request with the default (title ascending) sort.
    pub fn new(scope: BrowseScope, offset: i64, limit: i64) -> Self {
        Self {
            scope,
            filter: None,
            sorts: Vec::new(),
            offset,
            limit,
            cursor: None,
        }
    }

    /// Attach (or clear) the keyset position for this page.
    pub fn with_cursor(mut self, cursor: Option<BrowseCursor>) -> Self {
        self.cursor = cursor;
        self
    }
}

/// Serialize an ordered sort list to the comma-separated token form.
pub fn serialize_sort_keys(keys: &[SortKey]) -> String {
    keys.iter()
        .map(|key| sort_token(*key))
        .collect::<Vec<_>>()
        .join(",")
}

/// Parse a comma-separated sort list; `None` when any token is unknown (the
/// caller rejects rather than silently dropping a key).
pub fn parse_sort_keys(value: &str) -> Option<Vec<SortKey>> {
    let mut keys = Vec::new();
    for token in value.split(',') {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        keys.push(parse_sort_key(token)?);
    }
    Some(keys)
}

/// An ordered sort-key list, as persisted — a newtype over the parsed keys.
///
/// Stored smart playlists keep their sorts in one TEXT column in the canonical
/// token form ([`serialize_sort_keys`]). The newtype decodes that column once,
/// at the database boundary (see the `sqlx` impls below), so readers receive
/// the typed list instead of re-parsing a string on every evaluation. An empty
/// list means "engine default" (title ascending).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SortKeys(Vec<SortKey>);

impl SortKeys {
    /// Wrap an already-parsed sort list.
    pub fn new(keys: Vec<SortKey>) -> Self {
        Self(keys)
    }

    /// The keys in order.
    pub fn as_slice(&self) -> &[SortKey] {
        &self.0
    }

    /// Consume the newtype, yielding the ordered keys.
    pub fn into_inner(self) -> Vec<SortKey> {
        self.0
    }

    /// True when the list is empty (the engine's title-ascending default).
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Parse the canonical token form; `None` when any token is unknown.
    pub fn parse(value: &str) -> Option<Self> {
        parse_sort_keys(value).map(Self)
    }
}

impl From<Vec<SortKey>> for SortKeys {
    fn from(keys: Vec<SortKey>) -> Self {
        Self(keys)
    }
}

impl From<&[SortKey]> for SortKeys {
    fn from(keys: &[SortKey]) -> Self {
        Self(keys.to_vec())
    }
}

impl AsRef<[SortKey]> for SortKeys {
    fn as_ref(&self) -> &[SortKey] {
        self.as_slice()
    }
}

impl std::fmt::Display for SortKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&serialize_sort_keys(&self.0))
    }
}

// SQLite TEXT <-> newtype delegation: the column holds the canonical token
// list, so decoding is where an unknown token becomes a clean row error.
impl sqlx::Type<sqlx::Sqlite> for SortKeys {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }

    fn compatible(ty: &<sqlx::Sqlite as sqlx::Database>::TypeInfo) -> bool {
        <String as sqlx::Type<sqlx::Sqlite>>::compatible(ty)
    }
}

impl<'q> sqlx::Encode<'q, sqlx::Sqlite> for SortKeys {
    fn encode(
        self,
        buf: &mut <sqlx::Sqlite as sqlx::Database>::ArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, Box<dyn std::error::Error + Send + Sync>> {
        <String as sqlx::Encode<'q, sqlx::Sqlite>>::encode(self.to_string(), buf)
    }

    fn encode_by_ref(
        &self,
        buf: &mut <sqlx::Sqlite as sqlx::Database>::ArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, Box<dyn std::error::Error + Send + Sync>> {
        <String as sqlx::Encode<'q, sqlx::Sqlite>>::encode_by_ref(&self.to_string(), buf)
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for SortKeys {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let raw = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        Self::parse(&raw)
            .ok_or_else(|| format!("stored smart playlist sort keys are invalid: {raw}").into())
    }
}

/// The serialized token for one sort key (`rating_desc`).
pub fn sort_token(key: SortKey) -> String {
    let field = match key.field {
        SortField::Title => "title",
        SortField::Added => "added",
        SortField::Updated => "updated",
        SortField::Year => "year",
        SortField::ReleaseDate => "release_date",
        SortField::Rating => "rating",
        SortField::MarinerPopularity => "popularity",
        SortField::MarinerScore => "mariner_score",
        SortField::Runtime => "runtime",
        SortField::Size => "size",
        SortField::EpisodeCount => "episode_count",
        SortField::SeasonCount => "season_count",
        SortField::NextAirDate => "next_air_date",
    };
    let direction = match key.direction {
        SortDirection::Asc => "asc",
        SortDirection::Desc => "desc",
    };
    format!("{field}_{direction}")
}

/// Parse a compact sort token like `rating_desc` / `title_asc` into a key.
///
/// Returns `None` for an unknown field or direction — the API rejects those
/// with a 422 rather than silently falling back.
pub fn parse_sort_key(token: &str) -> Option<SortKey> {
    let (field, direction) = token.rsplit_once('_')?;
    let field = match field {
        "title" => SortField::Title,
        "added" => SortField::Added,
        "updated" => SortField::Updated,
        "year" => SortField::Year,
        "release_date" | "release" => SortField::ReleaseDate,
        "rating" => SortField::Rating,
        "popularity" | "mariner_popularity" => SortField::MarinerPopularity,
        "mariner_score" | "score" | "mariner" => SortField::MarinerScore,
        "runtime" => SortField::Runtime,
        "size" => SortField::Size,
        "episode_count" | "episodes" => SortField::EpisodeCount,
        "season_count" | "seasons" => SortField::SeasonCount,
        "next_air_date" | "next_air" => SortField::NextAirDate,
        _ => return None,
    };
    let direction = match direction {
        "asc" => SortDirection::Asc,
        "desc" => SortDirection::Desc,
        _ => return None,
    };
    Some(SortKey { field, direction })
}

/// Validate one clause without compiling it.
///
/// The vocabulary's *rules* live with the vocabulary: which operators a field
/// accepts, which value type each field carries, and how deep a tree may nest.
/// The compiler calls this before emitting SQL and the smart-playlist service
/// calls it at create/update time, so a bad rule is rejected before it is ever
/// stored (/022 — a repository builds queries, it does not own domain
/// invariants).
pub fn validate_clause(
    field: FilterField,
    operator: FilterOperator,
    value: &FilterValue,
) -> Result<(), ModelError> {
    if let FilterValue::TextList(values) = value
        && values.len() > MAX_FILTER_LIST_VALUES
    {
        return Err(ModelError::InvalidModel("filter list has too many values"));
    }
    match field {
        FilterField::Genre | FilterField::Person => {
            if !matches!(operator, FilterOperator::In | FilterOperator::NotIn) {
                return Err(ModelError::InvalidModel(
                    "this filter accepts only 'in' or 'not_in'",
                ));
            }
            expect_text_list(operator, value)?;
        }
        FilterField::AddedWithinDays => {
            let days = expect_number(value)?;
            if days <= 0 {
                return Err(ModelError::InvalidModel(
                    "added_within_days must be a positive number of days",
                ));
            }
        }
        FilterField::Watched => {
            expect_bool(value)?;
        }
        FilterField::Company | FilterField::Network => {
            if operator != FilterOperator::Contains {
                return Err(ModelError::InvalidModel(
                    "this filter accepts only the 'contains' operator",
                ));
            }
            let text = expect_text(value)?;
            if text.trim().is_empty() {
                return Err(ModelError::InvalidModel(
                    "this filter value must not be empty",
                ));
            }
        }
        FilterField::OriginalLanguage | FilterField::Country => {
            if !matches!(
                operator,
                FilterOperator::Eq | FilterOperator::In | FilterOperator::NotIn
            ) {
                return Err(ModelError::InvalidModel(
                    "this filter accepts only equality or membership operators",
                ));
            }
            if matches!(operator, FilterOperator::In | FilterOperator::NotIn) {
                expect_text_list(operator, value)?;
            } else {
                expect_text(value)?;
            }
        }
        FilterField::Title => {
            if operator != FilterOperator::Contains {
                return Err(ModelError::InvalidModel(
                    "title accepts only the 'contains' operator",
                ));
            }
            let text = expect_text(value)?;
            if text.trim().is_empty() {
                return Err(ModelError::InvalidModel(
                    "title filter value must not be empty",
                ));
            }
        }
        FilterField::Kind | FilterField::Library | FilterField::ContentRating => {
            if !matches!(
                operator,
                FilterOperator::Eq
                    | FilterOperator::NotEq
                    | FilterOperator::In
                    | FilterOperator::NotIn
            ) {
                return Err(ModelError::InvalidModel(
                    "this filter accepts only equality or membership operators",
                ));
            }
            if matches!(operator, FilterOperator::In | FilterOperator::NotIn) {
                expect_text_list(operator, value)?;
            } else {
                expect_text(value)?;
            }
        }
        FilterField::Year
        | FilterField::Rating
        | FilterField::Runtime
        | FilterField::Added
        | FilterField::ReleaseDate => {
            if matches!(
                operator,
                FilterOperator::In
                    | FilterOperator::NotIn
                    | FilterOperator::Contains
                    | FilterOperator::Eq
                    | FilterOperator::NotEq
            ) {
                return Err(ModelError::InvalidModel(
                    "this numeric filter accepts only comparison operators",
                ));
            }
            match (field, value) {
                // A rating is a 0-10 score and keeps its fraction.
                (FilterField::Rating, FilterValue::Float(_)) => {}
                (FilterField::Rating, FilterValue::Number(_)) => {}
                // Every other numeric field is a whole number.
                (_, FilterValue::Number(_)) => {}
                _ => {
                    return Err(ModelError::InvalidModel(
                        "this filter expects a numeric value",
                    ));
                }
            }
        }
        FilterField::MarinerScore => {
            if matches!(
                operator,
                FilterOperator::In
                    | FilterOperator::NotIn
                    | FilterOperator::Contains
                    | FilterOperator::Eq
                    | FilterOperator::NotEq
            ) {
                return Err(ModelError::InvalidModel(
                    "mariner_score accepts only comparison operators",
                ));
            }
            match value {
                FilterValue::Number(n) if (0..=100).contains(n) => {}
                FilterValue::Float(amount)
                    if amount.is_finite() && (0.0..=100.0).contains(amount) => {}
                _ => {
                    return Err(ModelError::InvalidModel(
                        "mariner_score expects a finite number between 0 and 100",
                    ));
                }
            }
        }
        FilterField::ProviderScore => {
            if matches!(
                operator,
                FilterOperator::In
                    | FilterOperator::NotIn
                    | FilterOperator::Contains
                    | FilterOperator::Eq
                    | FilterOperator::NotEq
            ) {
                return Err(ModelError::InvalidModel(
                    "provider_score accepts only comparison operators",
                ));
            }
            match value {
                FilterValue::ProviderScore {
                    provider,
                    threshold,
                    ..
                } => {
                    if provider.trim().is_empty() {
                        return Err(ModelError::InvalidModel(
                            "provider_score requires a provider",
                        ));
                    }
                    if !threshold.is_finite() || !(0.0..=100.0).contains(threshold) {
                        return Err(ModelError::InvalidModel(
                            "provider_score threshold must be between 0 and 100",
                        ));
                    }
                }
                _ => {
                    return Err(ModelError::InvalidModel(
                        "provider_score expects a provider-score value",
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The deepest a filter tree may nest. Deep nesting is always a mistake (the
/// live toolbar is one flat AND group; a saved playlist is two levels) and an
/// unbounded walk over client-supplied JSON is cost the caller controls.
pub const MAX_FILTER_DEPTH: usize = 8;

/// The most children one group may hold — bounds the emitted SQL's size (and
/// its bound-parameter count) for a hand-written body.
pub const MAX_FILTER_CHILDREN: usize = 256;

/// Maximum values in one `in`/`not_in` list. Mirrors the generic `IN` chunking
/// ceiling so a hand-written filter cannot build an unbounded bind list.
pub const MAX_FILTER_LIST_VALUES: usize = 500;

/// Validate a whole filter tree (see [`validate_clause`]).
pub fn validate_filter_node(node: &FilterNode) -> Result<(), ModelError> {
    validate_filter_node_at(node, 0)
}

fn validate_filter_node_at(node: &FilterNode, depth: usize) -> Result<(), ModelError> {
    if depth > MAX_FILTER_DEPTH {
        return Err(ModelError::InvalidModel("filter groups nest too deeply"));
    }
    match node {
        FilterNode::Clause {
            field,
            operator,
            value,
        } => validate_clause(*field, *operator, value),
        FilterNode::Group { children, .. } => {
            if children.is_empty() {
                return Err(ModelError::InvalidModel(
                    "filter group requires at least one child",
                ));
            }
            if children.len() > MAX_FILTER_CHILDREN {
                return Err(ModelError::InvalidModel(
                    "filter group has too many children",
                ));
            }
            for child in children {
                validate_filter_node_at(child, depth + 1)?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sort_key_accepts_field_and_direction() {
        assert_eq!(
            parse_sort_key("rating_desc"),
            Some(SortKey {
                field: SortField::Rating,
                direction: SortDirection::Desc,
            })
        );
        assert_eq!(
            parse_sort_key("title_asc"),
            Some(SortKey {
                field: SortField::Title,
                direction: SortDirection::Asc,
            })
        );
    }

    #[test]
    fn parse_sort_key_rejects_unknown_tokens() {
        assert_eq!(parse_sort_key("nonsense_desc"), None);
        assert_eq!(parse_sort_key("rating_sideways"), None);
        assert_eq!(parse_sort_key("rating"), None);
    }

    #[test]
    fn filter_node_round_trips_through_json() {
        let node = FilterNode::Group {
            conjunction: Conjunction::And,
            children: vec![
                FilterNode::clause(
                    FilterField::Genre,
                    FilterOperator::In,
                    FilterValue::TextList(vec!["action".to_owned()]),
                ),
                FilterNode::clause(
                    FilterField::Year,
                    FilterOperator::Gte,
                    FilterValue::Number(1990),
                ),
            ],
        };
        let json = serde_json::to_value(&node).expect("serialize");
        let parsed: FilterNode = serde_json::from_value(json).expect("deserialize");
        assert_eq!(parsed, node);
    }

    // ---- Property tests: untrusted filter trees ----

    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

    /// Run one property with a fixed seed and a CI-sized case count.
    fn assert_property<S: Strategy>(
        strategy: S,
        check: impl Fn(S::Value) -> Result<(), TestCaseError>,
    ) {
        let config = Config {
            cases: 128,
            ..Config::default()
        };
        let rng = TestRng::deterministic_rng(RngAlgorithm::ChaCha);
        let mut runner = TestRunner::new_with_rng(config, rng);
        runner
            .run(&strategy, check)
            .expect("property must hold for every generated filter tree");
    }

    fn arb_filter_field() -> impl Strategy<Value = FilterField> {
        prop::sample::select(vec![
            FilterField::Title,
            FilterField::Kind,
            FilterField::Genre,
            FilterField::Year,
            FilterField::Rating,
            FilterField::Runtime,
            FilterField::Added,
            FilterField::AddedWithinDays,
            FilterField::ReleaseDate,
            FilterField::ContentRating,
            FilterField::Library,
            FilterField::Person,
            FilterField::Watched,
            FilterField::Company,
            FilterField::Network,
            FilterField::OriginalLanguage,
            FilterField::Country,
            FilterField::MarinerScore,
            FilterField::ProviderScore,
        ])
    }

    fn arb_filter_operator() -> impl Strategy<Value = FilterOperator> {
        prop::sample::select(vec![
            FilterOperator::Eq,
            FilterOperator::NotEq,
            FilterOperator::Gt,
            FilterOperator::Gte,
            FilterOperator::Lt,
            FilterOperator::Lte,
            FilterOperator::In,
            FilterOperator::NotIn,
            FilterOperator::Contains,
        ])
    }

    fn arb_score_metric() -> impl Strategy<Value = ScoreMetric> {
        prop::sample::select(vec![
            ScoreMetric::UserRating,
            ScoreMetric::CriticRating,
            ScoreMetric::Popularity,
        ])
    }

    fn arb_filter_value() -> impl Strategy<Value = FilterValue> {
        prop_oneof![
            any::<String>().prop_map(FilterValue::Text),
            any::<i64>().prop_map(FilterValue::Number),
            // Finite only: JSON has no NaN/Infinity representation.
            (-1.0e9f64..1.0e9).prop_map(FilterValue::Float),
            any::<bool>().prop_map(FilterValue::Bool),
            proptest::collection::vec(any::<String>(), 0..=MAX_FILTER_LIST_VALUES + 1)
                .prop_map(FilterValue::TextList),
            (any::<String>(), arb_score_metric(), -1.0e9f64..1.0e9).prop_map(
                |(provider, metric, threshold)| FilterValue::ProviderScore {
                    provider,
                    metric,
                    threshold,
                }
            ),
        ]
    }

    fn arb_filter_node() -> impl Strategy<Value = FilterNode> {
        let leaf = (
            arb_filter_field(),
            arb_filter_operator(),
            arb_filter_value(),
        )
            .prop_map(|(field, operator, value)| FilterNode::clause(field, operator, value));
        leaf.prop_recursive(4, 32, 4, |inner| {
            (
                prop::sample::select(vec![Conjunction::And, Conjunction::Or]),
                proptest::collection::vec(inner, 0..5),
            )
                .prop_map(|(conjunction, children)| FilterNode::Group {
                    conjunction,
                    children,
                })
        })
    }

    /// Any tree that serialized must deserialize back to the identical value —
    /// saved smart playlists are stored and reloaded as JSON.
    #[test]
    fn arbitrary_filter_nodes_round_trip_through_json() {
        assert_property(arb_filter_node(), |node| {
            let json = serde_json::to_value(&node).expect("serialize");
            let parsed: FilterNode = serde_json::from_value(json).expect("deserialize");
            prop_assert_eq!(parsed, node);
            Ok(())
        });
    }

    /// Validation is a total function over arbitrary client-supplied trees: it
    /// may reject, never panic. Validation is monotonic — a validated tree's
    /// children (and their children) must validate too, so a caller can never
    /// accept a parent while one subtree is invalid.
    #[test]
    fn validation_never_panics_and_is_monotonic() {
        assert_property(arb_filter_node(), |node| {
            if validate_filter_node(&node).is_ok()
                && let FilterNode::Group { children, .. } = &node
            {
                for child in children {
                    prop_assert!(
                        validate_filter_node(child).is_ok(),
                        "a validated group's child must validate: {child:?}"
                    );
                }
            }
            Ok(())
        });
    }

    /// Depth and width limits reject at the exact boundary instead of
    /// recursing unboundedly or panicking.
    #[test]
    fn depth_and_width_limits_reject_at_the_boundary() {
        fn wrap(depth: usize) -> FilterNode {
            let mut node = FilterNode::clause(
                FilterField::Year,
                FilterOperator::Gte,
                FilterValue::Number(1990),
            );
            for _ in 0..depth {
                node = FilterNode::Group {
                    conjunction: Conjunction::And,
                    children: vec![node],
                };
            }
            node
        }

        // A chain of N groups puts the clause at depth N; MAX is the deepest
        // accepted depth, one more is rejected.
        assert!(validate_filter_node(&wrap(MAX_FILTER_DEPTH)).is_ok());
        assert!(validate_filter_node(&wrap(MAX_FILTER_DEPTH + 1)).is_err());

        let wide = FilterNode::Group {
            conjunction: Conjunction::And,
            children: vec![wrap(0); MAX_FILTER_CHILDREN],
        };
        assert!(validate_filter_node(&wide).is_ok());

        let too_wide = FilterNode::Group {
            conjunction: Conjunction::And,
            children: vec![wrap(0); MAX_FILTER_CHILDREN + 1],
        };
        assert!(validate_filter_node(&too_wide).is_err());

        let empty = FilterNode::Group {
            conjunction: Conjunction::Or,
            children: Vec::new(),
        };
        assert!(validate_filter_node(&empty).is_err());
    }

    #[test]
    fn text_list_length_is_capped_at_the_in_chunk_ceiling() {
        let list = |len| FilterValue::TextList((0..len).map(|i| format!("v{i}")).collect());
        assert!(
            validate_clause(
                FilterField::Genre,
                FilterOperator::In,
                &list(MAX_FILTER_LIST_VALUES)
            )
            .is_ok()
        );
        assert!(
            validate_clause(
                FilterField::Genre,
                FilterOperator::In,
                &list(MAX_FILTER_LIST_VALUES + 1)
            )
            .is_err()
        );
    }
}
