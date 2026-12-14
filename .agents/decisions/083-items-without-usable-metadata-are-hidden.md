---
id: 083
title: "Items without usable metadata are hidden from user-facing listings"
area: backend
date: 2026-10-04
status: accepted
enforced_by:
  - crates/db/src/models/browse_query/tests.rs
---

# ADR-083: Items without usable metadata are hidden from user-facing listings

## Rule

Breaks the earlier behavior where an unenriched item surfaced everywhere as a
card with the Mariner mark and its UUID as the title. That is a broken product
view, not an honest empty state. Mariner is pre-alpha, so no user-facing list
must pay for an item that has nothing to show.

## Rules

- A media item is **presentable** when it has a `media_metadata` row whose
  title is usable: either a real provider match, or a fallback row with a
  non-empty (filename-derived) title. A title override also makes it
  presentable, so an admin can rescue an item from the editor.
- A **non-presentable** item is hidden from every user-facing listing surface:
  library/genre/person/collection browse (the compound browse engine), search,
  the curated home rails, and continue-watching/up-next.
- Direct item/show/season **detail** endpoints still resolve by id — the admin
  health queue links to them to resolve the item.
- A **show** is presentable when `tv_shows.title` is non-empty after trim, or
  when at least one of its episodes is presentable. A provider match is not
  required for shows; missing episodes do not hide a show with a usable title.
- `needs_review` (an ambiguous-but-usable match) is **not** a hiding reason.
  Such items surface with a "best-effort match, pending review" badge instead
  of a broken card.

## Consequences

- The predicate lives once in the shared DB fragment
  `crates/db/src/models/media_item/repo/filters.rs` and is used by browse,
  search, home, and show lists; pagination totals must use the same predicate
  as the rows.
- Enrichment remains the path that adds provider metadata and artwork; the
  admin resolve workflow is the human fallback.

## Enforcement

- `crates/db/src/models/browse_query/tests.rs` — the tests that prove this decision.

## Amendments

- 2026-12-14 — a show is presentable on a non-empty `tv_shows.title` or a presentable episode; a provider match is no longer required; enforcement points at the shared predicate tests in `browse_query/tests.rs` (MAR-244, ADR-108).
