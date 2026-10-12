# ADR-080: Cross-provider score normalization and the Mariner score

Every metadata provider reports quality/attention on its own scale — TMDb
`vote_average` (0–10), IMDb (0–10), Rotten Tomatoes (0–100), Metacritic
(0–100), and TVDb `score` which is a raw relevance signal (0–100 000) that is
**not** a rating at all (`crates/providers/src/providers/tvdb.rs:1892`).
Storing the match provider's `vote_average`/`vote_count`/`score` verbatim
(`media_metadata`, `tv_shows.score`) means a "rating" sort means something
different per entity, and adding providers would make it worse. Filtering "by
Rotten Tomatoes score" is impossible today. This ADR introduces one normalized
**Mariner score** every source contributes to, plus per-provider filtering.

- **Per-provider registry (`provider_scores`).** A polymorphic table in the
  shape of `provider_ids` (ADR-067, migration `20260824000001`):
  `(entity_type, entity_id, provider, metric)` → native `value`,
  `scale_min`, `scale_max`, `sample_size`, `normalized` (0–100),
  `updated_at`. One row per provider metric; storing every source is the
  "no-waste" direction ADR-067 already set. Writes go through the WriteActor
  (the delete-handler cleanup invariant mirrors `provider_ids`).
- **Metric taxonomy.** `user_rating` and `critic_rating` are quality signals;
  `popularity` is an attention signal; `votes` is a sample size. A provider
  contributes only the metrics it actually has; a missing metric is absent,
  never zero.
- **Normalization is a pure function.** `normalize(provider, metric, value)`
  maps a native value onto 0–100. Ratings scale linearly from the provider's
  declared range (0–10 → ×10; 0–100 → identity; 0–5 → ×20). Unbounded
  attention signals (`popularity`, TVDb `score`) use `log1p` compression then
  a clamped anchor, because a linear scale is meaningless across providers.
  The scale table and constants live with the function and are unit-tested —
  no magic numbers at call sites.
- **One aggregate, tooltipped.** `media_metadata.mariner_score` and
  `tv_shows.mariner_score` (0–100) are the weighted mean of a row's normalized
  quality metrics; `mariner_popularity` is the same over attention metrics.
  Weight = provider credibility × `log1p(sample_size)`, so a 9.0 with 5 votes
  does not outrank an 8.5 with 300 000. The UI labels it "Mariner score" with
  a tooltip stating it is normalized across all sources. Native provider
  values remain on `provider_scores` and in tooltips.
- **The engine sorts by the aggregate, filters by either.** `SortField::
  MarinerScore` / `MarinerPopularity`, `FilterField::MarinerScore` (normalized
  bounds), and `FilterField::ProviderScore` carrying a new structured
  `FilterValue::ProviderScore { provider, metric, threshold }` compiled against
  `provider_scores.normalized`. The legacy `SortField::Popularity` token
  aliases to `MarinerPopularity` (its old per-branch `vote_count`/`score`
  mapping is deleted). Per-provider sort is deliberately out of scope —
  per-provider **filter** is what a user asks for.
- **Data lifecycle.** `provider_scores` is additive and restored on
  re-enrichment; there is no backfill of historical rows (founding premise —
  the pre-existing single-provider columns are re-derived on the next enrich,
  not migrated). The legacy `vote_average`/`vote_count`/`score` columns stay
  as native match-provider fields for DTOs and NFO, not as ranking inputs.
- **Extensibility is the point.** Adding a provider (or an external ratings
  service such as OMDb/Rotten Tomatoes) means adding a scale entry and a
  metric mapping — no schema change, no engine change, and every existing
  filter/sort keeps working.

A single match-provider rating cannot be compared across entities, and a
provider-specific column per source does not scale to "ten more providers".
One normalized registry plus one aggregate makes sorting, filtering, and the
home ranker (ADR-082) speak the same language, while keeping the raw provider
truth queryable.

**Amendment (2026-10-09):** two clarifications the sweep recorded. (1) `votes`
is a sample size only — it is never blended as an attention signal; the
aggregate's attention side is `popularity` alone. (2) The sample-size
confidence term is `1.0 + ln(1 + votes)` (a floor of 1.0, so a zero-sample
rating is not discarded entirely), not the bare `ln(1+votes)` the original text
implied. (3) The legacy `rating` sort **and** filter stay on the native
match-provider columns (a `rating` sort/filter must agree), while the cross-provider
dimension is the normalized `mariner_score` (its own sort/filter); new UI should prefer
`mariner_score`, and per-source filtering goes through `provider_score`.
