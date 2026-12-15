---
id: 068
title: "Artwork variants + first-class local image cache"
area: backend
date: 2026-10-04
status: amended
enforced_by:
  - crates/core/src/services/catalog/image.rs
---

# ADR-068: Artwork variants + first-class local image cache

## Rule

Artwork is a first-class subsystem, not a hotlinked poster URL: every item
keeps poster + backdrop (episodes keep their still), harvested per provider,
stored as variants, and served through a **local fetch-through cache** so the
UI works offline. Origin URLs in the DB stay the source of truth; the cache
is derived data.

- **Variant table (`media_item_images`, migration `…_artwork_images.sql`):**
  every variant (kind, provider, url, dims, language, score, sort) + cache
  state (`content_type`, `cached_at`, `cached_size`). `poster_url` + new
  `backdrop_url` on `media_metadata`/`tv_shows`/`tv_seasons` stay the
  denormalized read fast-path (list DTOs never pay a group-join); the write
  path updates them from the best row per kind. `ON DELETE RESTRICT`, added
  to the FK-order cascades (ADR-074).
- **Deterministic cache path** (`{cache_dir}/{owner_id}/{kind}/{image_id}`,
  no extension; content-type from the row) so cleanup is one
  `remove_dir_all` per item via the existing `CacheCleaner`. Eviction =
  delete file + clear `cached_*`.
- **Providers harvest images:** TMDb `backdrop_path` (already in every
  payload — zero extra requests); TVDb `series|movies/{id}/artworks` with the
  type map resolved via `artwork/types` (never hardcoded ids); NFO `<fanart>`.
  iTunes/MusicBrainz stay poster-only.
- **Movie `still_url` fix:** movies write a real `backdrop_url`; `still_url`
  stays episode-only.
- **Serving:** `GET /items/{id}/images/{kind}` (auth-gated) — cache hit →
  serve; miss → fetch origin (shared rate-limited client), validate it's an
  image, store, serve; origin failure → 302 to origin. Bounded semaphore +
  per-key in-flight dedupe. CSP `img-src 'self' https: data:` (`https:` keeps
  the 302-to-origin fallback and still-hotlinked headshots rendering — the
  cache is a progressive fill, not a hard block).
- **People headshots** (regression fix): `people_images` gives people the
  same variant shape; `GET /people/{id}/images/headshot` serves through the
  cache; `reconcile_people` upserts a headshot per member and refreshes
  `people.headshot_url` — including reused people.
- **Config `[images]`:** `cache_dir`, `enabled` (false → DTOs return origin
  URLs), `max_concurrent_downloads`, `max_cache_mb`, `prefetch`.
- **Cleanup split:** sync `CacheCleaner` for item/library deletion;
  `ImageMaintenance` (a `MaintenanceTask`: orphan sweep, size-capped LRU)
  from startup + a daily loop — the scheduled-jobs runner later (the trait is
  the seam).
- **No TTL, no backfill, except provider cache-age bounds:** artwork is
  long-lived (size-capped LRU, not TTL); pre-alpha repo has no legacy data to
  seed. **Amendment (2026-12-15, MAR-246):** providers with a configured
  refresh maximum age (TMDb's six-month caching restriction) also evict cached
  image bytes past that age in `ImageMaintenance`; rows survive with
  `cached_at` cleared so a fresh request refetches.
- **Art picker:** `GET /items/{id}/images` (variants + best-of-kind
  `selected`), variant serve, and `PUT …/select` promoting via a **metadata
  override** (`poster_url`/`backdrop_url`) — the choice survives
  re-enrichment and maintenance can never prune it. Refresh (`ArtworkFetcher`)
  and local asset files deferred.

Hotlinking one provider URL makes the UI hostage to third-party availability.
The Jellyfin model — fetch through a local cache, never hotlink — needs zero
migration (existing URLs become the fetch source), the denormalized columns
keep every DTO read path untouched, and the single-writer architecture keeps
the new table's writes inside the WriteActor (ADR-014).

## Enforcement

- `crates/core/src/services/catalog/image.rs` — the tests that prove this decision.
