# User Profiles, Personas & Preferences (MAR-155)

An account is a credential + an admin flag; a **profile** is the viewer who
renders. This doc describes the behaviour; the API surface lives in the
OpenAPI spec and the ADR is ADR-072.

## The split

| Concept | Owns |
|---|---|
| Account (`users`) | username, password/PIN hash, admin flag, sessions |
| Profile (`profiles`) | display name, persona `kind`, theme override, avatar, content ceiling, preferences |
| Device | a client installation (browser/app), identified by a server-issued opaque token; groups its sessions and is revocable/renameable/mergeable |

The relationship is **strict 1:1, with no switching**. Every account is born
with its profile in one atomic write, so an account without a profile cannot
exist. Content rows (favorites, playback state, collections, smart
playlists, downloads, sessions) stay keyed by `user_id` because 1:1 makes a
re-key pointless. The middleware resolves the profile in the same session
JOIN it already needed.

## Personas (`kind`)

`kind` is **admin-set** and recorded on the profile: `standard | kid |
grandparent`. It selects the built-in persona **theme package** (ADR-089) when
the user has not chosen one; a user may override the visual package with
`profiles.theme_id` via `PUT /api/v1/me/theme`. The render-blocking boot
payload applies the resolved package; the old persona-only shell registry
(ADR-078) is superseded and removed.

Policy that must survive a user override is enforced after resolution: a `kid`
profile always gets rating text hidden (`showRatingText = false`), whichever
package it selects. Large targets and the readable type scale are properties of
the grandparent/kid packs, not an enforced override — choosing another package
changes them, and "System default" returns to the persona pack. Access is still
the library grants plus the content ceiling. Over-limit items stay hidden by the
existing parental pushdown; the PIN gate for lifting a limit is separate.

## Avatars

Built-in art only (no upload). The 81 WebP assets live under
`web/public/avatars/`; `web/src/features/profile/lib/avatar-art.ts` holds the
canonical `AVATAR_KEYS` manifest and a drift test reads the directory so the
two cannot diverge. The backend validates only the key *shape*
(`^[0-9]{1,2}(-[0-9]{1,2})?$`), so an unknown-but-well-formed key reaches the
web, which falls back to initials. `null`/missing renders initials.

## Preferences

`crates/core/src/profile/preferences.rs` declares every key a profile may store —
type, default, and section. The same table drives validation (an unknown key
or bad value is a 422 before any write), the defaults returned when a
profile has no override, and the UI grouping. The registry is the contract,
mirroring `EDITABLE_SETTINGS`.

Wave 1 (eight keys, sections Playback / Subtitles):

| Key | Kind | Default |
|---|---|---|
| `playback.autoplay_next` | bool | `true` |
| `playback.next_up_wait` | int 0–30 (seconds) | `10` |
| `playback.on_finish` | oneof `stay`/`home`/`details` | `"stay"` |
| `playback.resume_behaviour` | oneof `ask`/`resume`/`restart` | `"ask"` |
| `playback.default_volume` | percent 0–100 | `70` |
| `subtitles.default_mode` | oneof `off`/`always`/`foreign_audio` | `"always"` |
| `subtitles.preferred_language` | ISO 639-1 or `""` | `""` |
| `subtitles.prefer_forced` | bool | `false` |

Preferences are presentation/UX state and are **never an authorization
input**. The player reads them from the shared query cache: volume seeds from
the preference and writes back debounced, autoplay-next is an optimistic
switch, `next_up_wait` is the seconds the next-up card counts down before the
next episode starts (0 runs it straight away with no card; only meaningful
while autoplay is on, so its control is disabled when autoplay is off — the
stored value is untouched). `resume_behaviour` gates the resume dialog,
`on_finish` decides what happens when playback ends with **no** next episode
(a movie or the last episode: stay on the last frame, go home, or open the
item's detail page — the next-episode path is untouched), and
subtitles resolve through a pure client-side `selectSubtitleTrack` (ADR-056)
until burn-in (MAR-111) needs the same rule server-side.

## Self-service surface (`me` tag)

`/auth/me` embeds the profile. The caller's own profile, password,
preferences, watch stats, and sessions live under `/api/v1/me/*`; nothing
takes a target id from the path, so there is no id to abuse. A foreign
session id is a 404, never a 403 (ADR-071).

## What is not here

- **Switching / multiple profiles** — needs a content re-key; out of scope.
- **Avatar upload** — needs an upload + sanitization pipeline.
- **Metadata language** — a per-library attribute (MAR-156), not a viewer
  preference.
- **Over-limit PIN gate** — MAR-081, security-sensitive.
