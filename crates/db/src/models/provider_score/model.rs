//! Provider score model — the cross-provider score vocabulary and the pure
//! normalization/aggregation behind the Mariner score.
//!
//! Every provider reports quality/attention on its own scale; this module maps
//! a native value onto a common 0..100 axis and blends all of an entity's
//! samples into the two aggregate columns the browse engine reads. Nothing
//! here touches the database — it is pure and unit-tested.

use serde::{Deserialize, Serialize};

use crate::models::error::ModelError;

/// The entity a score attaches to — the scoreable subset of
/// [`ProviderIdEntity`](crate::models::provider_id::ProviderIdEntity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScoreEntity {
    Movie,
    Show,
    Season,
    Episode,
}

impl ScoreEntity {
    pub fn as_str(&self) -> &'static str {
        match self {
            ScoreEntity::Movie => "movie",
            ScoreEntity::Show => "show",
            ScoreEntity::Season => "season",
            ScoreEntity::Episode => "episode",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "movie" => Some(ScoreEntity::Movie),
            "show" => Some(ScoreEntity::Show),
            "season" => Some(ScoreEntity::Season),
            "episode" => Some(ScoreEntity::Episode),
            _ => None,
        }
    }
}

/// A provider score metric.
///
/// `user_rating`/`critic_rating` are quality signals that feed the Mariner
/// score; `popularity`/`votes` are attention signals that feed the Mariner
/// popularity. A provider contributes only the metrics it actually reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScoreMetric {
    UserRating,
    CriticRating,
    Popularity,
    Votes,
}

impl ScoreMetric {
    pub fn as_str(&self) -> &'static str {
        match self {
            ScoreMetric::UserRating => "user_rating",
            ScoreMetric::CriticRating => "critic_rating",
            ScoreMetric::Popularity => "popularity",
            ScoreMetric::Votes => "votes",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "user_rating" => Some(ScoreMetric::UserRating),
            "critic_rating" => Some(ScoreMetric::CriticRating),
            "popularity" => Some(ScoreMetric::Popularity),
            "votes" => Some(ScoreMetric::Votes),
            _ => None,
        }
    }

    /// Whether this metric is a quality signal (feeds `mariner_score`).
    pub fn is_quality(self) -> bool {
        matches!(self, ScoreMetric::UserRating | ScoreMetric::CriticRating)
    }

    /// Whether this metric is an attention signal (feeds `mariner_popularity`).
    /// `Votes` is a sample size, never a blended signal.
    pub fn is_attention(self) -> bool {
        matches!(self, ScoreMetric::Popularity)
    }
}

/// A not-yet-persisted score row. `normalized()` derives the 0..100 value the
/// repository stores, so callers never compute it by hand.
#[derive(Debug, Clone, PartialEq)]
pub struct NewProviderScore {
    pub entity: ScoreEntity,
    pub entity_id: String,
    /// Lowercase provider source slug (e.g. `tmdb`, `tvdb`, `imdb`).
    pub provider: String,
    pub metric: ScoreMetric,
    pub value: f64,
    pub scale_min: f64,
    pub scale_max: f64,
    /// The provider's vote/rating count when it exposes one.
    pub sample_size: Option<i64>,
}

impl NewProviderScore {
    /// The native value mapped onto 0..100 (see [`normalize`]), rounded to two
    /// decimals so persisted values are stable and byte-comparable.
    pub fn normalized(&self) -> f64 {
        round2(normalize(
            self.metric,
            self.value,
            self.scale_min,
            self.scale_max,
        ))
    }
}

/// A persisted score row, as read back from `provider_scores`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderScore {
    pub id: String,
    pub entity: ScoreEntity,
    pub entity_id: String,
    pub provider: String,
    pub metric: ScoreMetric,
    pub value: f64,
    pub scale_min: f64,
    pub scale_max: f64,
    pub sample_size: Option<i64>,
    pub normalized: f64,
    pub updated_at: i64,
}

/// One normalized sample — the input to [`aggregate`].
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreSample {
    pub provider: String,
    pub metric: ScoreMetric,
    pub normalized: f64,
    pub sample_size: Option<i64>,
}

impl From<&ProviderScore> for ScoreSample {
    fn from(score: &ProviderScore) -> Self {
        Self {
            provider: score.provider.clone(),
            metric: score.metric,
            normalized: score.normalized,
            sample_size: score.sample_size,
        }
    }
}

/// Map a provider-native value onto 0..100.
///
/// Ratings scale linearly across the declared `[scale_min, scale_max]`.
/// Attention signals (`popularity`/`votes`) are unbounded and heavy-tailed, so
/// they use `log1p` compression with `scale_max` as the 100 anchor. The result
/// is always clamped to 0..100.
pub fn normalize(metric: ScoreMetric, value: f64, scale_min: f64, scale_max: f64) -> f64 {
    match metric {
        ScoreMetric::UserRating | ScoreMetric::CriticRating => {
            let span = scale_max - scale_min;
            if span <= 0.0 {
                return 0.0;
            }
            ((value - scale_min) / span * 100.0).clamp(0.0, 100.0)
        }
        ScoreMetric::Popularity | ScoreMetric::Votes => {
            let floor = scale_min.max(0.0);
            let ceiling = scale_max.max(floor);
            if ceiling <= 0.0 {
                return 0.0;
            }
            let clamped = value.max(floor).max(0.0);
            (clamped.ln_1p() / ceiling.ln_1p() * 100.0).clamp(0.0, 100.0)
        }
    }
}

/// The native scale for a `(provider, metric)` pair.
///
/// These are the anchors the normalizer trusts; they are tuning constants, not
/// external API contracts. Unknown providers fall back to a 0–10 rating scale
/// (the most common rating axis). TVDb's raw relevance `score` is the one
/// documented 0–100 000 axis (`crates/providers/src/providers/tvdb.rs`).
pub fn provider_scale(provider: &str, metric: ScoreMetric) -> (f64, f64) {
    let p = provider.to_ascii_lowercase();
    match metric {
        ScoreMetric::CriticRating => (0.0, 100.0),
        ScoreMetric::UserRating => match p.as_str() {
            "rottentomatoes" | "rt" | "metacritic" => (0.0, 100.0),
            _ => (0.0, 10.0),
        },
        ScoreMetric::Popularity => match p.as_str() {
            "tvdb" => (0.0, 100_000.0),
            _ => (0.0, 1_000.0),
        },
        ScoreMetric::Votes => (0.0, 1_000_000.0),
    }
}

/// Provider credibility weight. All providers currently weigh equally; the
/// hook exists so a known-noisy source can be down-weighted without touching
/// call sites.
pub fn provider_weight(provider: &str) -> f64 {
    match provider.to_ascii_lowercase().as_str() {
        "tvdb" => 0.8,
        _ => 1.0,
    }
}

/// The rule that turns one sample into its aggregation weight: provider
/// credibility × sample-size confidence (a rating with five votes must not
/// outrank one with 300 000). The `1.0 +` floor keeps a zero-sample rating
/// from being discarded entirely.
fn sample_weight(sample: &ScoreSample) -> f64 {
    let votes = sample.sample_size.unwrap_or(0).max(0) as f64;
    provider_weight(&sample.provider) * (1.0 + votes.ln_1p())
}

/// Blend an entity's samples into `(mariner_score, mariner_popularity)`, each
/// `None` when no sample of that kind exists. Values are rounded to two
/// decimals so equal inputs always produce byte-identical columns.
pub fn aggregate(samples: &[ScoreSample]) -> (Option<f64>, Option<f64>) {
    let blended = |predicate: fn(ScoreMetric) -> bool| -> Option<f64> {
        let mut weighted_sum = 0.0;
        let mut weight_total = 0.0;
        for sample in samples.iter().filter(|s| predicate(s.metric)) {
            let weight = sample_weight(sample);
            weighted_sum += sample.normalized * weight;
            weight_total += weight;
        }
        (weight_total > 0.0).then(|| round2(weighted_sum / weight_total))
    };
    (
        blended(ScoreMetric::is_quality),
        blended(ScoreMetric::is_attention),
    )
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Build the score rows one provider's fetched metadata contributes.
///
/// `vote_average` is a user rating, `vote_count` is its sample size, and
/// `score` is the provider's popularity/relevance signal. Empty values
/// contribute nothing — a provider that reports no score adds no row.
pub fn scores_from_provider_metadata(
    entity: ScoreEntity,
    entity_id: &str,
    provider: &str,
    vote_average: Option<f64>,
    vote_count: Option<i64>,
    score: Option<f64>,
) -> Vec<NewProviderScore> {
    let provider = provider.to_ascii_lowercase();
    let mut rows = Vec::new();

    if let Some(value) = vote_average {
        let (scale_min, scale_max) = provider_scale(&provider, ScoreMetric::UserRating);
        rows.push(NewProviderScore {
            entity,
            entity_id: entity_id.to_owned(),
            provider: provider.clone(),
            metric: ScoreMetric::UserRating,
            value,
            scale_min,
            scale_max,
            sample_size: vote_count,
        });
    }
    if let Some(value) = score {
        let (scale_min, scale_max) = provider_scale(&provider, ScoreMetric::Popularity);
        rows.push(NewProviderScore {
            entity,
            entity_id: entity_id.to_owned(),
            provider,
            metric: ScoreMetric::Popularity,
            value,
            scale_min,
            scale_max,
            sample_size: None,
        });
    }
    rows
}

/// Validate a score row before it is persisted — the invariants that make the
/// normalization meaningful (a non-finite value or an inverted scale is a bug,
/// not data).
pub fn validate_score(score: &NewProviderScore) -> Result<(), ModelError> {
    if !score.value.is_finite() {
        return Err(ModelError::InvalidModel("score value must be finite"));
    }
    if !score.scale_min.is_finite() || !score.scale_max.is_finite() {
        return Err(ModelError::InvalidModel("score scale must be finite"));
    }
    if score.scale_max <= score.scale_min {
        return Err(ModelError::InvalidModel(
            "score scale_max must exceed scale_min",
        ));
    }
    if score.provider.trim().is_empty() || score.entity_id.trim().is_empty() {
        return Err(ModelError::InvalidModel(
            "score provider and entity id must not be empty",
        ));
    }
    Ok(())
}
