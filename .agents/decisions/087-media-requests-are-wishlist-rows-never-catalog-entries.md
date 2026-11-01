---
id: 087
title: "Media requests are wishlist rows, never catalog entries"
area: backend
date: 2026-10-28
status: accepted
enforced_by:
  - crates/core/src/services/social/request.rs
---

# ADR-087: Media requests are wishlist rows, never catalog entries

## Rule

A media request records what a non-admin wants, not what the server owns.

1. A provider request stores a **server-fetched snapshot** of the provider
   item (provider, canonical provider id, movie/TV type, title, year,
   overview, poster, runtime, release date, rating data). The client never
   supplies the snapshot; it only selects a provider candidate. The create
   path fetches the provider's **lightweight display summary** only — never
   the full enrichment fetch (credits/people fan-out), which is unrelated to
   the stored snapshot and can take seconds. Stored text is normalized
   (control/bidi/zero-width characters stripped) and `poster_url` is kept only
   when it is a bounded `https://` URL, because the snapshot renders in every
   inbox viewer's browser.
2. A **manual request** is the provider-unavailable fallback: the user supplies
   a title and an optional description. It is only exposed by the UI when
   provider search/create is disabled or failing; a healthy search with no
   matches does not offer it.
3. Neither source creates, reserves, or mutates a `media_items` row, a
   library, or any catalog table. Mariner does not acquire media. The admin
   adds the file and scans it, then marks the request `added`.
4. The lifecycle is `pending -> added | declined | exists`. Only an admin may
   resolve; a requester may delete their own request while it is `pending`.
   `exists` is an admin assertion that the title was already in the library.
5. Requests are private to their requester; admins see all. There is no guest
   request surface (MAR-063 is closed).
6. There are no per-user quotas, pending caps, duplicate guards, or per-user
   provider-search rate limits in v1. Input-size validation and the provider
   gateway's existing pacing are the only bounds. This is an **accepted v1
   availability trade-off**, recorded here rather than only in the migration:
   pacing bounds rate, not queued work, so a deployed server should front the
   provider-search surface with a reverse-proxy connection/rate limit until a
   per-user concurrency bound is designed.
7. `provider_ids` may be read at search/inbox time to show an informational
   "owned" tag (scoped to the viewer's granted libraries) and an "in library"
   action for provider requests. It is not a precondition for `exists` and
   never applies to manual requests.

## Consequences

The request table is a wishlist/audit record and can be deleted without
touching the library. A future “auto-add” feature must be a separate,
explicitly decided design, not a quiet extension of request creation.

## Enforcement

- `crates/core/src/services/social/request.rs` — the lifecycle, snapshot,
  ownership, and no-catalog-write tests that prove this decision.
