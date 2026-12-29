---
id: 067
title: "Multiprovider IDs & no-waste multi-source enrichment"
area: backend
date: 2026-10-04
status: amended
enforced_by:
  - crates/db/src/models/provider_id/tests.rs
  - crates/db/src/write_actor/replacement/ownership/schema_tests.rs
  - crates/core/src/services/catalog/enrichment/tests/replacement.rs
---

# ADR-067: Multiprovider IDs & no-waste multi-source enrichment

## Rule

- **Movie affinity:** `provider_ids` owns global identity bindings. A movie's
  `franchise_id` is scoped to its provider, independent of user collections.
  `movie_match_evidence` stores the current match's own remote aliases so
  multiple editions can share evidence without transferring a registry key.
  Same-key automatic refresh may retain missing aliases; explicit replacement
  clears both fields even on the same key. Never infer aliases from old claims
  or title overrides. See the related movie tests in the catalog service.

Identity is resolved through ids, never names. Every provider id for every
entity lives in a polymorphic `provider_ids` registry; enrichment harvests
every relevant provider field (not a lossy subset) for movies, TV and music.

- **`provider_ids` registry (migration `20260824000001`):** one row per
  `(entity_type, provider, provider_key)`; `entity_id` is polymorphic → **no
  SQL FK** (deliberate ADR-024/030 exception — a typed newtype can't reference
  whatever table `entity_type` names). Deletion is enforced by the write-actor
  delete handlers (`delete_for_entity`), not CASCADE; all writes via WriteActor.
- **Source priority (D1):** match-provider-wins, secondary fills nulls only.
- **Identity (D2, IMDb-first bridge):** shared remote ids (TVDb remits
  IMDb/TMDB/EIDR; TMDb remits `imdb_id`/`tvdb_id`) + each provider's own id.
  No name matching for identity.
- **Show-first pipeline:** a TV scan enqueues one `EnrichmentTask::Show` per
  show (zero per-episode tasks); show enrichment writes the show and seasons
  first, then episodes + provider ids + trailers in bounded serial chunks,
  episodes matched to local files by `(season, episode)`, NFO/override-preserving. Progress
  stays item-honest (`episodes_written` on `BulkEnrichmentProgress`); admin
  `enqueue_show` enqueues the same single show task.
- **Per-season fan-out (D9):** serial, gateway-paced, lenient — a failed
  season fetch WARNs and leaves the season without episodes.
- **Manual resolve (D4, amended 2026-12-26):** explicit admin Apply replaces
  match-owned metadata atomically per root after a complete fetch. This includes
  every local season and episode, even absent or previously verified ones.
  Protect NFO ownership and local overrides. Automatic enrichment keeps its
  bounded, additive path and must not restore a superseded identity.
  Apply verifies the returned identity and the inventory before lossy mapping.
  Errors fetching item/show/season artwork, ratings, credits, episodes and
  translations abort replacement; absent optional fields on successful
  records remain absent. Extra lookups for shared people's cross-provider
  ids and localized names are best effort: they enrich independent people,
  whose existing records are never cleared by Apply. Linked TV files use
  the parent provider and exact slot; changing series requires show Apply.
- **Ownership (D4, amended 2026-12-28):** even same-key Apply resets provider
  fields and owned links before upsert and rebuilds derived data. Protect
  file identity, shared entities, pinned artwork and user state. Migrations
  must classify new mixed-row fields and relations in the writer policy that
  generates cleanup SQL. Split whole-row rules before mixing ownership.
- **Id-only reconcile:** `write_cast`/`write_crew`/`write_genres`/
  `write_companies` reuse an existing row claiming any candidate id, seed
  every observed id, else create. People collapse cross-provider via the
  harvested IMDb id; genres reconcile per-provider by id only (no shared
  genre id across providers), with one recorded exception: name reuse when
  id-first misses, because `genres.name` is UNIQUE — matched by **normalized**
  name ("Science Fiction" ≡ "Science-Fiction"). Companies are first-class
  (`companies` + `media_x_company`).
- **No-waste (D8):** movies/music persist the same breadth as TV
  (`EnrichItemFull`: status/tagline/budget/revenue/remote ids/cast/crew/
  trailers). Show-level cast/crew are a recorded deferral — attached to
  episodes, no show-level join rows yet.
- **No config toggles (D5):** rollback = merging phases in order; every phase
  is additive. Phase 6 (legacy dedupe/backfill) dropped — the system boots
  fresh on the id-first path.

**Amendment (2026-08-29, production finding):** search-time **cross-provider
consensus** is the sanctioned name-matching exception to D2 — when every
provider rejects its candidates as ambiguous, align the rejects by normalized
title (+ year) and trust a candidate returned by >1 DISTINCT provider.
Search-time disambiguation only; it never writes identity (persisted under
the provider id, id-first as always).

A single loose `provider_id` column can't express multi-provider provenance,
and names can't prove identity. Id-first reconciliation is additive within a
match. An explicit correction establishes a new match: retaining old ids or
filling missing fields from the superseded work would conflate two identities.

## Enforcement

- `crates/db/src/models/provider_id/tests.rs` — the tests that prove this decision.
- `crates/db/src/write_actor/replacement/ownership/schema_tests.rs` — schema drift and populated resets.
- `crates/core/src/services/catalog/enrichment/tests/replacement.rs` — Apply ownership.
