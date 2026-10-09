//! Home feed ordering — the deterministic cold-start ranker.
//!
//! The home feed's discovery surfaces (the featured hero, and any future
//! top-rated rail) are ordered by a pure policy rather than raw recency, so a
//! fresh server — where recency carries no meaning — still looks intentional.
//! The ranker is deterministic and model-free: it blends the normalized
//! Mariner score (quality) and popularity with recency, and spreads picks
//! across libraries so one large library cannot dominate the hero.
//!
//! This is the permanent non-AI fallback. A future rhythm-aware ranker can
//! replace the policy behind the same interface.

use std::collections::HashMap;

/// One rankable discovery candidate — the fields the cold-start blend needs,
/// kept free of the browse-entry types so the policy is trivially testable.
#[derive(Debug, Clone, PartialEq)]
pub struct RankInput {
    /// Stable identity (id string) — used only for the diversity key fallback.
    pub id: String,
    /// The library this candidate belongs to (the diversity key).
    pub library_id: String,
    /// Normalized Mariner quality score (0–100), when known.
    pub quality: Option<f64>,
    /// Normalized Mariner attention score (0–100), when known.
    pub popularity: Option<f64>,
    /// Last-updated timestamp (unix seconds).
    pub updated_at: i64,
}

/// Relative weights of the cold-start blend. Documented constants, not magic
/// numbers: quality is the strongest signal, attention next, recency a
/// tiebreaker that also orders entirely-unscored libraries (today's behavior).
const WEIGHT_QUALITY: f64 = 0.55;
const WEIGHT_POPULARITY: f64 = 0.25;
const WEIGHT_RECENCY: f64 = 0.20;
/// Penalty applied per already-chosen candidate from the same library.
const DIVERSITY_PENALTY: f64 = 0.15;

/// Order candidate indices best-first for the cold start.
///
/// `now` is the reference clock for the recency term (caller-supplied so the
/// result is a pure function of its inputs). Greedy selection applies the
/// diversity penalty, so a library that already contributed a pick needs a
/// sufficiently stronger candidate to contribute again.
pub fn rank(inputs: &[RankInput], now: i64) -> Vec<usize> {
    let mut remaining: Vec<usize> = (0..inputs.len()).collect();
    let mut chosen: Vec<usize> = Vec::with_capacity(inputs.len());
    let mut per_library: HashMap<&str, usize> = HashMap::new();

    while !remaining.is_empty() {
        let mut best: Option<(usize, f64)> = None; // (position in `remaining`, adjusted score)
        for (position, &index) in remaining.iter().enumerate() {
            let base = base_score(&inputs[index], now);
            let penalty = DIVERSITY_PENALTY
                * *per_library
                    .get(inputs[index].library_id.as_str())
                    .unwrap_or(&0) as f64;
            let adjusted = base - penalty;
            match best {
                Some((_, current)) if current >= adjusted => {}
                _ => best = Some((position, adjusted)),
            }
        }
        let Some((position, _)) = best else { break };
        let index = remaining.remove(position);
        chosen.push(index);
        *per_library
            .entry(inputs[index].library_id.as_str())
            .or_insert(0) += 1;
    }

    chosen
}

/// The un-penalized cold-start score for one candidate.
fn base_score(input: &RankInput, now: i64) -> f64 {
    let quality = input.quality.map(|q| q / 100.0).unwrap_or(0.0);
    let popularity = input.popularity.map(|p| p / 100.0).unwrap_or(0.0);
    let age_days = (now - input.updated_at).max(0) as f64 / 86_400.0;
    let recency = 1.0 / (1.0 + age_days);
    WEIGHT_QUALITY * quality + WEIGHT_POPULARITY * popularity + WEIGHT_RECENCY * recency
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(
        library: &str,
        quality: Option<f64>,
        popularity: Option<f64>,
        age_days: i64,
    ) -> RankInput {
        RankInput {
            id: format!("{library}-{age_days}"),
            library_id: library.to_owned(),
            quality,
            popularity,
            updated_at: 1_000_000 - age_days * 86_400,
        }
    }

    #[test]
    fn higher_quality_ranks_first() {
        let inputs = vec![
            candidate("a", Some(60.0), None, 0),
            candidate("b", Some(95.0), None, 0),
            candidate("c", Some(80.0), None, 0),
        ];
        assert_eq!(rank(&inputs, 1_000_000), vec![1, 2, 0]);
    }

    #[test]
    fn with_no_scores_recency_wins() {
        let inputs = vec![
            candidate("a", None, None, 30),
            candidate("b", None, None, 1),
            candidate("c", None, None, 10),
        ];
        assert_eq!(rank(&inputs, 1_000_000), vec![1, 2, 0]);
    }

    #[test]
    fn popularity_breaks_quality_ties() {
        let inputs = vec![
            candidate("a", Some(80.0), Some(10.0), 0),
            candidate("b", Some(80.0), Some(90.0), 0),
        ];
        assert_eq!(rank(&inputs, 1_000_000), vec![1, 0]);
    }

    #[test]
    fn diversity_spreads_picks_across_libraries() {
        // Library "big" has two strong candidates; library "other" one slightly
        // weaker. Without diversity both big ones would lead; the penalty lets
        // the other library into the top two.
        let inputs = vec![
            candidate("big", Some(95.0), None, 0),
            candidate("big", Some(94.0), None, 0),
            candidate("other", Some(88.0), None, 0),
        ];
        let order = rank(&inputs, 1_000_000);
        assert_ne!(
            (order[0], order[1]),
            (0, 1),
            "two same-library picks must not lead the cold start"
        );
        assert!(order[..2].contains(&2), "the other library must surface");
    }

    #[test]
    fn rank_is_a_permutation_of_all_candidates() {
        let inputs = vec![
            candidate("a", Some(10.0), None, 5),
            candidate("b", None, Some(50.0), 0),
            candidate("c", None, None, 1),
        ];
        let mut order = rank(&inputs, 1_000_000);
        order.sort_unstable();
        assert_eq!(order, vec![0, 1, 2]);
    }
}
