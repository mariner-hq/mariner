---
id: 072
title: "Profiles own viewer persona and preferences"
area: backend
date: 2026-10-04
status: amended
enforced_by:
  - crates/db/src/models/profile/tests.rs
---

# ADR-072: Profiles own viewer persona and preferences

## Rule

MAR-155 introduced a **profile** as the viewer persona distinct from the
account and the device, with **strict 1:1 account↔profile and no profile
switching** (a deliberate v1 simplification; multi-profile is a future
migration, not a current abstraction). The account carries credentials and
the admin flag; the profile carries the persona, the avatar, the content
ceiling, and the preference registry.

### Rules

1. **1:1 and no switching.** Every account has exactly one profile,
   created atomically with the account (`WriteCommand::CreateUserWithProfile`)
   so an account can never exist without one. There is no active-profile
   pointer, no switcher, and no per-device profile. A second profile for an
   account is a `DuplicateProfile` (409).
2. **Content state stays account-keyed.** Favorites, playback state,
   collections, smart playlists, downloads, and sessions remain keyed by
   `user_id` because the relationship is 1:1 — re-keying them to
   `profile_id` buys nothing today. The middleware derives the profile from
   the same session JOIN (`sessions → users → profiles`).
3. **`kind` is an admin-set persona preset**, not an authorization input.
   `standard | kid | grandparent`. It selects the built-in persona theme pack
   (ADR-089); a user may override the visual package with `profiles.theme_id`,
   but persona policy (e.g. rating visibility) still applies. `kind` and
   `max_content_rating` are admin-only; the owner may edit their display name,
   avatar, and theme choice.
4. **Profiles never grant or restrict access by themselves.** The content
   ceiling is enforced by the existing parental pushdown; preferences are
   presentation/UX state and are **never an authorization input**. Access
   is still the library grants plus the ceiling.
5. **`/auth/me` embeds the profile.** `UserResponse` carries a nested
   `ProfileResponse` so the client's "who am I" shapes are extended, not
   duplicated (one query, no cache fan-out). The self-service surface lives
   under the new `me` tag.
6. **The preference registry is the single source of truth.** `PROFILE_PREFERENCES`
   in `crates/core/src/profile/preferences.rs` declares every key, type, default,
   and section; an unknown key or invalid value is rejected before write
   (never silently accepted). Like `EDITABLE_SETTINGS`, the registry is the
   contract.
7. **No backfill.** The migration creates `profiles` and
   `profile_preferences`, drops `users.max_content_rating`, and touches
   nothing else — existing dev databases are recreated (founding premise).

### Deferred (with blockers)

- **Multi-profile / switching** — needs a re-key of content tables and an
  active-profile notion; explicitly out of scope.
- **Custom avatar upload** — requires an upload pipeline + sanitization;
  built-in art only for now.
- **Metadata language as a profile preference** — moved out to a
  per-library attribute (MAR-156); it is a provider/scan concern, not a
  viewer preference.
- **Over-limit PIN gate** — over-limit items stay hidden (MAR-081); the
  gate is security-sensitive and separate.
- **Server-side subtitle selection** — the resolver is client-side until
  burn-in (MAR-111) needs the same rule server-side.

**Amendment (2026-10-03):** the refactor in ADR-073 relocates the profile
types and validators (`profile.rs`, `preferences.rs`, `services/profile.rs`,
`models/profile/*`, `models/profile_preference.rs`) across the new
`mariner-types`/`mariner-db`/`mariner-core` boundaries. The decision is
otherwise unchanged.

**Amendment (2026-11-28):** `profiles.theme_id` is a nullable per-user theme
override (ADR-089). It is presentation only, resolved before the persona preset
and the server default; persona policy still applies. The owner may set it via
`PUT /api/v1/me/theme`.

**Amendment (2026-12-16):** `interface.language` joins the registry (kind
`language`, default `""`, section `interface`) as the optional interface
language override; empty/reset matches device and server default, presentation only.

## Enforcement

- `crates/db/src/models/profile/tests.rs` — the tests that prove this decision.
