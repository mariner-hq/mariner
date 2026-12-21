---
id: 066
title: "`LibraryItem` — browse surfaces return structured, tagged entries"
area: backend
date: 2026-10-04
status: amended
enforced_by:
  - crates/api/src/routes/catalog/item/browse.rs
  - crates/api/src/listing_payload_tests.rs
---

# ADR-066: `LibraryItem` — browse surfaces return structured, tagged entries

## Rule

Browse/listing endpoints return a discriminated `LibraryItem` DTO, never a
flat `ItemResponse` pile: `kind`-tagged entries (`movie`/`music`/`tv`), where
a TV entry carries its show summary plus its total episode count — never its
season → episode subtree.

- DTOs (`dto/catalog`): `LibraryItemResponse` (`#[serde(tag = "kind")]` —
  `Movie { item: ItemSummaryResponse }` /
  `Music { item: ItemSummaryResponse }` /
  `Tv { show: ShowSummaryResponse, episode_count }`),
  `PaginatedLibraryItemsResponse { items, total, offset, limit }`.
- Listings return summary cards only: `ItemSummaryResponse` keeps the scalar
  metadata fields and drops `genres`, `cast`, `crew`, `trailers`, and
  `companies`; `ShowSummaryResponse` keeps scalar show metadata and has no
  episode subtree or credits. Detail endpoints (`ItemResponse`,
  `ShowResponse`, `ShowDetailResponse`, `SeasonDetailResponse`) keep the full
  collections.
- Every browse surface returns the summary entries: library items (type-aware
  by library type), movies, genre items, person credits, search, collections,
  smart playlists, guest-share items, and `GET /shows`.
- Flat listings return `ItemSummaryResponse` without detail collections:
  home rails (`continue_watching`, `up_next`, `favorites`), continue-watching,
  browse favorites, favorites, show/season episode listings, guest season
  listings, and music artist/album track listings. `show_title` +
  `season_number` remain list-specific nullable context fields on `up_next`
  so a card can label it without a season/show lookup.
- `ShowResponse.episode_count` stays absent; the TV listing entry carries
  `episode_count`, counted across every season-linked episode row in one
  batched per-page query (matching the old `seasons[].episodes.length`
  derivation, including missing rows, with no extra per-episode filtering).
  Clients read `entry.episode_count` instead of walking a subtree.
- The merged-table union (`SearchMatch` + hydration) is gone; the internal
  union query remains only as a pagination/ordering id source, shows hydrated
  via `hydrate_show_summaries` (batch count + show translations, no N+1).
- New UI code switches on `kind` (`web/src/lib/library-item.ts` helpers);
  never sniff fields to decide a kind; show-level surfaces consume shows,
  not episode piles.

A media item is a file; a show owns episodes. Flattening pushed shape-sniffing
into every consumer — a discriminated entry encodes the structure at the API
boundary, and listings stay card-sized instead of serializing every episode's
full metadata and credits.

**Amendment (2026-09-11, MAR-154):** the flat-`ItemResponse` enumeration above
included the home feed's `up_next` rail. Its entries are episodes (a file, not
a show subtree), and they carry two list-specific nullable fields —
`show_title` and `season_number`, null on every other surface — so the card can
say *which* show and season it is recommending.

**Amendment (2026-12-21, MAR-398):** listing payloads were slimmed to stop
serializing full TV subtrees and credits; `Tv` entries now carry
`episode_count` instead of `seasons`, flat listings use
`ItemSummaryResponse`, and the person-credits role line is no longer derived
from listing `cast`/`crew`.

## Enforcement

- `crates/api/src/routes/catalog/item/browse.rs` — the browse tests that prove
  this decision.
- `crates/api/src/listing_payload_tests.rs` — the cross-surface summary/detail
  regression tests and payload-budget guard.
