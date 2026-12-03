//! Provider score vocabulary and the pure normalization/aggregation behind the
//! Mariner score: each provider's native value is mapped onto a common 0..100
//! axis and blended into the two aggregate columns the browse engine reads.
//! Nothing here touches the database.

use serde::{Deserialize, Serialize};

use crate::models::error::ModelError;

/// The scoreable entity kinds — the subset of provider-id entities whose scores
/// are tracked.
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

/// `user_rating`/`critic_rating` are quality signals feeding `mariner_score`;
/// `popularity` is the attention signal feeding `mariner_popularity`. A
/// provider contributes only the metrics it reports, and a rating's vote count
/// travels as `sample_size` on the row, never as a metric of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScoreMetric {
    UserRating,
    CriticRating,
    Popularity,
}

impl ScoreMetric {
    pub fn as_str(&self) -> &'static str {
        match self {
            ScoreMetric::UserRating => "user_rating",
            ScoreMetric::CriticRating => "critic_rating",
            ScoreMetric::Popularity => "popularity",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "user_rating" => Some(ScoreMetric::UserRating),
            "critic_rating" => Some(ScoreMetric::CriticRating),
            "popularity" => Some(ScoreMetric::Popularity),
            _ => None,
        }
    }

    pub fn is_quality(self) -> bool {
        matches!(self, ScoreMetric::UserRating | ScoreMetric::CriticRating)
    }

    pub fn is_attention(self) -> bool {
        matches!(self, ScoreMetric::Popularity)
    }
}

/// A score row not yet persisted; `normalized()` derives the stored 0..100 value
/// so callers never compute it by hand.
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
    /// The native value mapped onto 0..100, rounded to two decimals so persisted
    /// values are stable and byte-comparable.
    pub fn normalized(&self) -> f64 {
        round2(normalize(
            self.metric,
            self.value,
            self.scale_min,
            self.scale_max,
        ))
    }
}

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

#[derive(Debug, Clone, PartialEq)]
pub struct ScoreSample {
    pub provider: String,
    pub metric: ScoreMetric,
    pub normalized: f64,
    pub sample_size: Option<i64>,
}

/// Map a provider-native value onto 0..100.
///
/// Ratings scale linearly across `[scale_min, scale_max]`. Popularity is
/// unbounded and heavy-tailed, so it is `log1p`-compressed with `scale_max` as
/// the 100 anchor. The result is always clamped to 0..100.
pub fn normalize(metric: ScoreMetric, value: f64, scale_min: f64, scale_max: f64) -> f64 {
    match metric {
        ScoreMetric::UserRating | ScoreMetric::CriticRating => {
            let span = scale_max - scale_min;
            if span <= 0.0 {
                return 0.0;
            }
            ((value - scale_min) / span * 100.0).clamp(0.0, 100.0)
        }
        ScoreMetric::Popularity => {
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

/// The native scale for a `(provider, metric)` pair — tuning constants, not
/// external API contracts. Unknown providers fall back to a 0–10 rating axis;
/// TVDb's relevance `score` is the one documented 0–100 000 axis.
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
    }
}

/// Provider credibility weight: TVDb's relevance-derived signals are
/// down-weighted to 0.8, every other source weighs 1.0.
pub fn provider_weight(provider: &str) -> f64 {
    match provider.to_ascii_lowercase().as_str() {
        "tvdb" => 0.8,
        _ => 1.0,
    }
}

/// Provider credibility × sample-size confidence, so a five-vote rating cannot
/// outrank a 300 000-vote one; the `1.0 +` keeps a zero-sample rating from being
/// discarded entirely.
fn sample_weight(sample: &ScoreSample) -> f64 {
    let votes = sample.sample_size.unwrap_or(0).max(0) as f64;
    provider_weight(&sample.provider) * (1.0 + votes.ln_1p())
}

/// Blend the samples into `(mariner_score, mariner_popularity)`, each `None`
/// when no sample of that kind exists. Rounded to two decimals so equal inputs
/// produce byte-identical columns.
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

/// Build the score rows one provider's fetched metadata contributes:
/// `vote_average` becomes a user rating (with `vote_count` as its sample size)
/// and `score` becomes popularity. A missing value adds no row.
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

/// Reject the invariants that make normalization meaningful — a non-finite
/// value or an inverted scale is a bug, not data.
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
