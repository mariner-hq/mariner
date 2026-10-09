//! Cross-provider score registry and the Mariner score aggregate.
//!
//! `provider_scores` stores every provider's native rating/attention metric
//! plus its value normalized to 0..100; the browse engine reads the normalized
//! aggregates (`mariner_score`, `mariner_popularity`) on the content rows.
//! Reads use the pool; all writes go through the WriteActor.

pub mod model;
pub mod repo;

pub use model::{
    aggregate, normalize, provider_scale, provider_weight, scores_from_provider_metadata,
    validate_score, NewProviderScore, ProviderScore, ScoreEntity, ScoreMetric, ScoreSample,
};
pub use repo::{delete_for_entity, find_for_entity, upsert_many};

#[cfg(test)]
mod tests;
