# Parental Controls (MAR-034)

Per-user content restriction built on MAR-023's free-text `content_rating`
column and MAR-033's per-user accounts. This doc describes the *behavior*;
the API surface is documented in the OpenAPI spec.

## Rating ordering

`content_rating` is free text, so enforcement needs an ordering. The curated
severity table lives in `crates/core/src/parental.rs` -- the **single source of
truth** for rating levels (SQL filters are built from its allow-list, never
from a second copy of the table):

| Level | MPAA (movies) | US TV guidelines |
|---|---|---|
| 1 | G | TV-Y, TV-Y7, TV-G |
| 2 | PG | TV-PG |
| 3 | PG-13 | TV-14 |
| 4 | R | TV-MA |
| 5 | NC-17 | -- |

Ratings outside the table (regional systems, provider variants) are treated
as **exceeding any configured maximum** (conservative: hide content whose
rating we cannot interpret). Items with **no rating data** (`NULL`) pass --
enforcement requires data, and blocking every un-enriched item would empty
restricted accounts. Both policies are documented v1 decisions.

## Enforcement -- at the query layer, not the UI

A restricted item never appears in any API response the restricted account is
entitled to. Two enforcement shapes, sharing one predicate builder
(`media_metadata::push_content_rating_filter`, ADR-014 -- it filters on that
table's column):

**Listings -- SQL pushdown** (`(mm.content_rating IS NULL OR
UPPER(mm.content_rating) IN (…))` in the query):

| Surface | Repo functions |
|---|---|
| Browse -- library items | `media_item::find_by_library_id_paginated` / `count_by_library_id` |
| Browse -- genre items | `media_item::find_by_genre_id_paginated` / `genre::count_items_by_genre` |
| Browse -- person credits | `media_item::find_by_person_id_paginated` / `person::count_items_by_person` |
| Search (MAR-015) | `media_item::search_by_title` / `count_search_by_title` |
| Smart playlists (MAR-026) | `smart_playlist::find_matching_items` / `count_matching_items` |
| Collections (MAR-016) | `collection::find_items_by_collection_id_paginated` / `count_items_by_collection_id` |
| Favorites (MAR-022) | `favorite::list_for_user_paginated` / `count_by_user_id` |
| Continue-watching (MAR-025) | `playback_state::find_continue_watching` (item **and** show rating) |
| Up next / home feed (MAR-154) | `playback_state::find_up_next` (item **and** show rating) |
| Shows / seasons (MAR-017) | `media_item::find_by_show_id_paginated` / `count_by_show_id` / season twins |
| Artists / albums (MAR-018) | `media_item::find_by_artist_id_paginated` / `count_by_artist_id` / album twins |

**TV is rated at the show level.** Episodes carry no content rating of their
own (providers rate the series), so enforcing only the item column would let a
restricted show's episodes through every playback surface. Listings that
surface episodes therefore join the show chain
(`media_metadata::push_episode_show_rating_join`) and apply the predicate to
`tv_shows.content_rating` as well; the single-item check below does the same on
one row (`media_item::find_restriction_ratings`). NULL still passes on both
columns — an unrated *show* stays visible, exactly as before.

**Single-item surfaces -- shared check** (`services/parental.rs`
`assert_item_viewable` → `ContentRestriction::allows(rating)` on the item's own
rating **and** its show's, 404 semantics):
item detail, direct-play streaming, HLS session start, subtitles (list +
serve), technical-info, playback-state (GET/PUT), next-up (restricted next
episode is suppressed as if the show ended), the enrichment trigger, the
metadata-override read/apply/clear endpoints, and the favorite/collection
**add** membership endpoints (closes the sequential-ID enumeration vector -- a
404, not a confirming success). Both shapes apply identical allow-list
semantics -- NULL passes, known ≤ max passes, unknown/above-max blocked
(conservative).

The handler resolves the effective restriction per request via
`ContentRestriction::for_session(user, pin_override_active)`: admins are never
restricted, and an active session override lifts the restriction. Detail-page
counts (library/genre/show) reflect the filtered totals; aggregate LIST-page
counts (`/libraries`, `/genres`, `/people`, all-shows, all-artists) are
deliberately unfiltered -- aggregate metadata, not content.

## PIN-gated session override

`POST /api/v1/auth/pin-override` verifies a short numeric PIN (4–8 digits,
Argon2id-hashed in `users.pin_hash`, separate from the account password) and
sets `sessions.pin_override_expires_at = sessions.expires_at` -- the override
lasts for the **remainder of the current session only** and never changes the
stored max rating. The middleware's session validation carries the derived
`pin_override_active` flag into every handler, so enforcement needs no extra
query per request. Wrong PIN → 401; no restriction/PIN configured → 422.

**Brute-force protection:** after 5 consecutive wrong attempts the PIN is
locked per-account (not per-session, so re-login cannot reset it) for 5
minutes (`users.pin_locked_until`) → 429 `too_many_requests` with the
retry window; a successful entry resets the counter and an expired lock is
cleared on the next attempt.

## Admin surface

`PUT /api/v1/users/{id}` (admin-only) sets `display_name`, `is_admin`,
`max_content_rating` (validated against the rating table, unknown → 422), and
`pin` (hashed; null clears). `UserResponse` exposes `max_content_rating`;
password and PIN hashes are never exposed.
