---
id: 066
title: "`LibraryItem` — browse surfaces return structured, tagged entries"
area: backend
date: 2026-10-04
status: amended
enforced_by:
  - crates/api/src/routes/catalog/item/browse.rs
---

# ADR-066: `LibraryItem` — browse surfaces return structured, tagged entries

## Rule

Browse/listing endpoints return a discriminated `LibraryItem` DTO, never a
flat `ItemResponse` pile: `kind`-tagged entries (`movie`/`music`/`tv`), where
a TV entry carries its full show → seasons → episodes subtree.

- DTOs (`dto.rs`): `LibraryItemResponse` (`#[serde(tag = "kind")]` —
  `Movie { item }` / `Music { item }` / `Tv { show, seasons }`),
  `TvSeasonEntryResponse { season, episodes }`,
  `PaginatedLibraryItemsResponse { items, total, offset, limit }`.
- Every browse surface returns it: library items (type-aware by library
  type), movies, genre items, person credits, search, collections, smart
  playlists, guest-share items.
- `ItemResponse` stays for file-tight lists where a flat list is unambiguous:
  item detail, season episode grids, favorites, continue-watching, and the home
  feed's up-next rail (one episode per show, carrying `show_title` +
  `season_number` so a card can label it without a season/show lookup).
- `ShowResponse.episode_count` is gone — derive `seasons[].episodes.length`
  client-side (single source of truth, no counter to drift).
- The merged-table union (`SearchMatch` + hydration) is gone; the internal
  union query remains only as a pagination/ordering id source, shows hydrated
  via `hydrate_shows` (batch, no N+1).
- New UI code switches on `kind` (`web/src/lib/library-item.ts` helpers);
  never sniff fields to decide a kind; show-level surfaces consume shows,
  not episode piles.

A media item is a file; a show owns episodes. Flattening pushed shape-sniffing
into every consumer — a discriminated entry encodes the structure at the API
boundary and the server walks a show's subtree once.

**Amendment (2026-09-11, MAR-154):** the flat-`ItemResponse` enumeration above
now includes the home feed's `up_next` rail. Its entries are episodes (a file,
not a show subtree), and they carry two list-specific nullable fields —
`show_title` and `season_number`, null on every other surface — so the card can
say *which* show and season it is recommending.

## Enforcement

- `crates/api/src/routes/catalog/item/browse.rs` — the tests that prove this decision.
