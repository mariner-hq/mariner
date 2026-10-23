//! Provider score tests — pure normalization/aggregation plus the registry
//! round-trip through the WriteActor.

use super::*;
use crate::test_support::test_db;

fn sample(
    provider: &str,
    metric: ScoreMetric,
    normalized: f64,
    sample_size: Option<i64>,
) -> ScoreSample {
    ScoreSample {
        provider: provider.to_owned(),
        metric,
        normalized,
        sample_size,
    }
}

#[test]
fn rating_normalization_maps_each_scale_to_percent() {
    // TMDb / IMDb are 0..10.
    assert_eq!(normalize(ScoreMetric::UserRating, 8.0, 0.0, 10.0), 80.0);
    // Rotten Tomatoes / Metacritic are 0..100.
    assert_eq!(normalize(ScoreMetric::CriticRating, 73.0, 0.0, 100.0), 73.0);
    // Clamped at the edges.
    assert_eq!(normalize(ScoreMetric::UserRating, 12.0, 0.0, 10.0), 100.0);
    assert_eq!(normalize(ScoreMetric::UserRating, -1.0, 0.0, 10.0), 0.0);
}

#[test]
fn popularity_normalization_is_log_compressed() {
    // Monotonic and bounded.
    let low = normalize(ScoreMetric::Popularity, 10.0, 0.0, 100_000.0);
    let high = normalize(ScoreMetric::Popularity, 90_000.0, 0.0, 100_000.0);
    assert!(low < high, "more popularity must normalize higher");
    assert!((0.0..=100.0).contains(&low) && (0.0..=100.0).contains(&high));
    // At the anchor it reaches 100.
    assert_eq!(
        normalize(ScoreMetric::Popularity, 100_000.0, 0.0, 100_000.0),
        100.0
    );
}

#[test]
fn aggregate_blends_quality_separately_from_attention() {
    let (score, popularity) = aggregate(&[
        sample("tmdb", ScoreMetric::UserRating, 80.0, Some(1000)),
        sample("rt", ScoreMetric::CriticRating, 90.0, None),
        sample("tmdb", ScoreMetric::Popularity, 40.0, None),
    ]);
    let score = score.expect("quality aggregate");
    assert!(
        score > 80.0 && score < 90.0,
        "between the two ratings: {score}"
    );
    assert_eq!(popularity, Some(40.0));
}

#[test]
fn aggregate_returns_none_without_samples() {
    assert_eq!(aggregate(&[]), (None, None));
    // Only attention present → no quality score.
    assert_eq!(
        aggregate(&[sample("tmdb", ScoreMetric::Popularity, 40.0, None)]),
        (None, Some(40.0))
    );
}

#[test]
fn only_popularity_is_an_attention_signal() {
    // Quality feeds `mariner_score`; popularity alone feeds `mariner_popularity`.
    assert!(ScoreMetric::Popularity.is_attention());
    assert!(!ScoreMetric::UserRating.is_attention());
    assert!(!ScoreMetric::CriticRating.is_attention());
    assert!(ScoreMetric::UserRating.is_quality());
    assert!(ScoreMetric::CriticRating.is_quality());
    assert!(!ScoreMetric::Popularity.is_quality());
}

#[test]
fn sample_size_confidence_breaks_a_tie_toward_the_bigger_sample() {
    // A lone rt rating of 100 vs. a tmdb rating of 0 with a huge sample: the
    // large sample must dominate, not the scale of the rating.
    let (score, _) = aggregate(&[
        sample("rt", ScoreMetric::CriticRating, 100.0, None),
        sample("tmdb", ScoreMetric::UserRating, 0.0, Some(1_000_000)),
    ]);
    assert!(score.expect("aggregate") < 50.0, "large sample dominates");
}

#[test]
fn provider_metadata_maps_to_rating_and_popularity_rows() {
    let rows = scores_from_provider_metadata(
        ScoreEntity::Movie,
        "item-1",
        "TMDb",
        Some(8.0),
        Some(1200),
        Some(42.0),
    );
    assert_eq!(rows.len(), 2);
    let rating = &rows[0];
    assert_eq!(rating.metric, ScoreMetric::UserRating);
    assert_eq!(rating.provider, "tmdb", "provider slug lowercased");
    assert_eq!(rating.sample_size, Some(1200));
    assert_eq!(rating.normalized(), 80.0);
    assert_eq!(rows[1].metric, ScoreMetric::Popularity);
    assert!(rows[1].sample_size.is_none());
}

#[test]
fn validate_score_rejects_inverted_scale_and_non_finite_values() {
    let mut bad = NewProviderScore {
        entity: ScoreEntity::Movie,
        entity_id: "item-1".to_owned(),
        provider: "tmdb".to_owned(),
        metric: ScoreMetric::UserRating,
        value: 8.0,
        scale_min: 10.0,
        scale_max: 0.0,
        sample_size: None,
    };
    assert!(validate_score(&bad).is_err());
    bad.scale_min = 0.0;
    bad.scale_max = 10.0;
    assert!(validate_score(&bad).is_ok());
    bad.value = f64::NAN;
    assert!(validate_score(&bad).is_err());
}

#[tokio::test]
async fn seed_find_and_delete_round_trip() {
    let db = test_db().await;
    let score = NewProviderScore {
        entity: ScoreEntity::Movie,
        entity_id: "item-1".to_owned(),
        provider: "tmdb".to_owned(),
        metric: ScoreMetric::UserRating,
        value: 8.4,
        scale_min: 0.0,
        scale_max: 10.0,
        sample_size: Some(500),
    };
    crate::test_support::seed_provider_score(&db.handle, &score).await;

    let found = find_for_entity(&db.pool, ScoreEntity::Movie, "item-1")
        .await
        .expect("find");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].normalized, 84.0);

    // A re-enrichment overwrites rather than duplicates.
    let updated = NewProviderScore {
        value: 9.0,
        ..score.clone()
    };
    crate::test_support::seed_provider_score(&db.handle, &updated).await;
    let found = find_for_entity(&db.pool, ScoreEntity::Movie, "item-1")
        .await
        .expect("find");
    assert_eq!(found.len(), 1, "unique per (entity, provider, metric)");
    assert_eq!(found[0].normalized, 90.0);

    delete_for_entity(&db.handle, ScoreEntity::Movie, "item-1")
        .await
        .expect("delete");
    let found = find_for_entity(&db.pool, ScoreEntity::Movie, "item-1")
        .await
        .expect("find");
    assert!(found.is_empty());
}
