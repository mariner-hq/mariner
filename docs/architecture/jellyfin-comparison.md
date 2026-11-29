# Jellyfin vs Mariner — comparison, not compatibility

> **Decision:** Mariner ships **no Jellyfin gateway or compatibility layer** in 0.1.0. The
> `crates/compat-jellyfin` adapter was built and then reverted. A future **import/migration flow**
> is a separate product effort. This document exists only so that decision is informed: where
> Jellyfin is stronger, where Mariner is stronger, and what a future migration path would need to
> cover.
>
> This is a product comparison, not a protocol specification. Treat unverified client/version
> details as things to confirm before committing to a migration.

## Where Jellyfin is stronger

| Area | Why |
|---|---|
| **Native clients** | Jellyfin has first-party/community clients on iOS, Android, Android TV, Apple TV, Roku, Kodi, desktop and more. Mariner is web-first today. |
| **Live TV / DVR** | Jellyfin has a mature Live TV + DVR + guide stack. Mariner does not implement it. |
| **Plugin ecosystem** | Jellyfin's plugin API and community plugins are a real moat. Mariner has a research report (A7) and no plugin implementation. |
| **Playback matrix breadth** | Jellyfin has years of client-profile negotiation, hardware decode/encode coverage, subtitle burn-in in streaming, SyncPlay and cast paths. Mariner covers direct/remux/HLS and several hardware encoders, but has open gaps (selectable audio, streaming ASS burn-in, some browser cells). |
| **Community/docs/ecosystem** | Jellyfin has a large user base, packaging ecosystem, guides and third-party integrations. Mariner is a WIP single-author project. |
| **Migration familiarity** | Users coming from Jellyfin/Plex have existing libraries, clients and mental models; Jellyfin already owns that surface. |

## Where Mariner is stronger (or deliberately different)

| Area | Why |
|---|---|
| **Single binary + SQLite** | Rust workspace, one binary, SQLite with a single-writer actor; no .NET runtime, no external DB requirement. Simpler to deploy and reason about. |
| **Resource discipline** | Bounded write lanes, job queue, HLS caps, mount-health circuit, shutdown child reaping, read-pool bound. Jellyfin's .NET server is mature but heavier by default. |
| **Modern web UI** | React SPA, declarative themes/personas, guest share pages, admin surfaces built around the native API. |
| **Local search / browse** | FTS5 search with fuzzy fallback, one compound browse engine, keyset pagination, provider-score normalization. |
| **Guest sharing** | Scoped, expiring, token-bound HLS shares with server invite flow — a first-class surface, not a plugin. |
| **Observability** | Prometheus `/metrics`, optional feature-gated OTel, live/ready health, session diagnostics, published performance targets. |
| **Threat model / security posture** | One SSRF boundary, server-side grant + rating on every content surface, read-only library roots, externalized auth/OIDC/device review. |
| **Data lifecycle** | Explicit RESTRICT/cascade policy, migration baseline, backup/restore drill, retention for caches/downloads. |

## What a future migration flow would need

Not a compatibility server — an **import/migration flow** (the decision deferred here):

1. **Read Jellyfin's data** (DB/config) into a staging model: users, libraries, items, metadata
   overrides, play state, favorites, collections, subtitles, images.
2. **Map identities and grants** to Mariner users/profiles and library grants; preserve parental
   ceilings.
3. **Map playback state** (position, completed, play count) without inventing history.
4. **Map paths** through a library-root rewrite, with a dry-run report of unmatched items.
5. **Idempotent, resumable import** with a rollback/backup path; never write into the Jellyfin
   source or the library roots.
6. **Verify** with counts/hashes and a sample playback run, then document what cannot be migrated.

That is a **data migration product**, not an HTTP adapter. It should be scoped and designed on its
own, with the same care as the 0.1.0 migration baseline.

## Non-goals for 0.1.0

- No Jellyfin-shaped routes, DTOs, auth tokens or discovery endpoints.
- No client-compatibility matrix for Jellyfin apps.
- No Jellyfin plugin API emulation.
- No promise that a Jellyfin client can connect to Mariner.

The device matrix (`docs/features/device-matrix.md`) covers Mariner's own web UI only.
