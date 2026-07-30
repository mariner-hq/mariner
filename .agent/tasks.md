# Task Queue

## Active

**Nothing**

## Backlog

## MAR-017: TV show/season/episode data model

### Context

`media_items` is flat — one row per file, no concept of a parent show or
season. Every TV-specific piece of the product (season tabs, an episode
list grouped under a show, "next episode," resume-within-a-season) has
nothing to bind to structurally. This is the single largest gap found in
the pre-streaming checkpoint review, and it blocks TV browsing
regardless of how complete the metadata providers are.

### Description

1. Additive migration:
   - `tv_shows` (id, `library_id` FK, `title`, `provider_id` nullable,
     `provider` nullable, `created_at`, `updated_at`) — the logical show,
     distinct from any single episode file.
   - `tv_seasons` (id, `show_id` FK → `tv_shows`, `season_number`,
     `provider_id` nullable, `created_at`, `updated_at`).
   - `media_items` gains two nullable columns: `season_id` (FK →
     `tv_seasons`) and `episode_number`. Both `NULL` for movies and music
     — only populated for items belonging to a TV library.
2. Repository modules per ADR-014: `models/tv_show.rs`, `models/tv_season.rs`,
   plus new functions on `media_item.rs` for linking/querying by season.

### Design decisions

- **`media_items` stays the single source of truth for files — no
  separate `episodes` table.** An episode is just a `media_item` with
  `season_id`/`episode_number` populated. This reuses all of MAR-004/005's
  scanning, dedup, and change-detection logic unchanged rather than
  forking a parallel code path for TV.
- **FK delete behavior follows the existing RESTRICT default**
  (`tv_shows.library_id`, `tv_seasons.show_id`, `media_items.season_id`
  all `ON DELETE RESTRICT`) — no silent cascade, consistent with every
  other table so far.
- **`UNIQUE(season_id, episode_number)`** on `media_items` — a schema-level
  guard against two files claiming the same episode slot within a season.

### Out of scope

- Actually populating these tables from a scan or a provider — that's
  MAR-024 (the enrichment pipeline)
- Any HTTP endpoint — a future task
- Multi-episode files (e.g. a single file containing two episodes) — not
  handled in v1, flag as a known limitation if encountered

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: insert a show, insert a season under it, link a
      media_item to a season+episode_number, duplicate
      `(season_id, episode_number)` is rejected, deleting a show with
      seasons fails (RESTRICT), deleting a season with linked media_items
      fails (RESTRICT), a media_item with `season_id = NULL` (a movie)
      round-trips correctly and is unaffected by any of this
- [ ] `.agent/context.md` updated with the schema and the "media_items
      stays the source of truth" rationale

### Key constraints from existing ADRs

- ADR-011: RESTRICT-by-default holds; no new CASCADE introduced here
- ADR-014: repository pattern, one file per table
- ADR-013: tests mandatory

### Dependencies

- MAR-003 (base schema and FK conventions this extends)

---

## MAR-018: Music artist/album data model

### Context

Same shape of gap as MAR-017, for music: no artist or album grouping,
no track number. "Browse by artist" isn't buildable on the current
schema any more than TV grouping was.

### Description

1. Additive migration:
   - `artists` (id, `name`, `provider_id` nullable, `provider` nullable,
     `created_at`, `updated_at`).
   - `albums` (id, `artist_id` FK → `artists`, `title`, `year` nullable,
     `provider_id` nullable, `created_at`, `updated_at`).
   - `media_items` gains two nullable columns: `album_id` (FK → `albums`)
     and `track_number`.
2. Repository modules: `models/artist.rs`, `models/album.rs`.

### Design decisions

- **No disc-number support in v1.** A multi-disc album's track numbering
  will collide if two discs both have a "track 1" — flagged explicitly as
  a known simplification rather than silently handled wrong. Revisit if
  it turns out to matter in practice.
- Same RESTRICT-by-default FK behavior as MAR-017, same reasoning.
- **No `UNIQUE(album_id, track_number)` constraint**, specifically
  because of the disc-number gap above — enforcing it now would incorrectly
  reject legitimate multi-disc albums. Revisit once disc-number support
  exists.

### Out of scope

- Disc-number support (see above)
- Compilation/various-artists album handling — flag as unhandled, not
  silently guessed at
- Population from scan/provider — MAR-024

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: insert an artist, insert an album under it, link a
      media_item to an album+track_number, deleting an artist with
      albums fails (RESTRICT), deleting an album with linked media_items
      fails (RESTRICT)
- [ ] `.agent/context.md` updated, explicitly noting the disc-number gap

### Key constraints from existing ADRs

- ADR-011, ADR-014, ADR-013 — same as MAR-017

### Dependencies

- MAR-003

---

## MAR-019: Genre taxonomy data model

### Context

No genre storage exists anywhere. This blocks the "Genre ▾" filter chip
already designed into the library grid UI, and blocks genre-based smart
playlist rules (MAR-026).

### Design decision — stated explicitly, per request

**Genres attach at the `media_item_id` level uniformly, for both movies
and TV, rather than at the show level for TV.** The alternative
considered and rejected: attaching genre to `tv_shows.id` for TV (genre
is conceptually a show-level property, not a per-episode one) and to
`media_item_id` for movies — a polymorphic join. Rejected because it
means every query that filters or displays genre needs to branch on
media type to know which table to join against, and the smart-playlist
engine (MAR-026) would need two separate code paths for the same rule.
The chosen approach accepts real redundancy (a show's genre gets
duplicated across every one of its episode rows) in exchange for one
uniform join everywhere genre is used. Revisit only if that redundancy
becomes a real editing/consistency problem in practice (e.g. genre drift
across episodes of the same show) — not a hypothetical one.

### Description

1. Additive migration: `genres` (id, `name` UNIQUE) and
   `media_item_genres` (`media_item_id` FK, `genre_id` FK,
   `UNIQUE(media_item_id, genre_id)`).
2. Repository module: `models/genre.rs`, plus join-query functions
   (`find_genres_for_item`, `find_items_by_genre`).

### Design decisions (continued)

- Both FKs `ON DELETE CASCADE` for `media_item_genres` specifically —
  losing a genre tag when the item or the genre itself is deleted is not
  meaningful data loss the way losing a whole row elsewhere would be.
  `genres.name` itself has no FK to anything and isn't deleted as a side
  effect of anything.

### Out of scope

- Genre hierarchy/subgenres — flat list only in v1
- Population from providers — MAR-024

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: create a genre, tag a media_item with it, tag one
      item with multiple genres, find all items for a genre, deleting a
      media_item removes its genre tags but not the `genres` row itself,
      duplicate tag is rejected
- [ ] `.agent/context.md` updated with the media_item-level decision and
      the explicit rejected alternative, so it doesn't read as an
      oversight later

### Key constraints from existing ADRs

- ADR-011: the CASCADE choice here is deliberate and documented, same
  pattern as MAR-016's `collection_items`
- ADR-014, ADR-013

### Dependencies

- MAR-003 (and conceptually MAR-017, since the rejected-alternative
  reasoning references `tv_shows` — no hard schema dependency, just
  design context)

---

## MAR-020: Cast & crew data model

### Context

TMDb/TVDb both return credits data; nothing captures it. The Movie
Detail page's "Cast" section (headshots, character names) has no data to
render today.

### Description

1. Additive migration:
   - `people` (id, `name`, `provider_id` nullable, `headshot_url`
     nullable, `created_at`, `updated_at`).
   - `media_item_cast` (`media_item_id` FK, `person_id` FK,
     `character_name` nullable, `billing_order` integer — for display
     ordering).
   - `media_item_crew` (`media_item_id` FK, `person_id` FK, `job` — e.g.
     "Director", "Writer").
2. Repository modules: `models/person.rs`, plus cast/crew join functions.

### Design decisions

- **Same convention as MAR-019, for consistency**: attaches at
  `media_item_id`, not at `tv_shows.id` for TV — same tradeoff, same
  rejected alternative, same reasoning. Stated once here rather than
  re-litigated.
- Both join tables use `ON DELETE CASCADE` on the `media_item_id` side
  (same reasoning as genre tags) and `ON DELETE CASCADE` on `person_id`
  too — if a `people` row is ever deleted, its cast/crew credits are
  meaningless without it.

### Out of scope

- Person detail pages / "other works by this actor" — future, needs an
  API layer that doesn't exist yet
- Population from providers — MAR-024

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: create a person, credit them as cast with a character
      name and billing order, credit a (possibly different) person as
      crew with a job title, find cast/crew for an item ordered by
      billing_order, deleting a media_item removes its credits but not
      the `people` rows
- [ ] `.agent/context.md` updated, referencing MAR-019's decision instead
      of re-explaining it

### Key constraints from existing ADRs

- ADR-011, ADR-014, ADR-013

### Dependencies

- MAR-003, MAR-019 (shares its attach-at-media_item-level convention)

---

## MAR-021: Probed technical/stream metadata

### Context

MAR-028 (formerly MAR-019, software transcoding) needs to decide
direct-play vs. transcode based on a file's actual codec/container —
that decision currently has nothing to check against. Without this
table, every stream request would need to re-probe the file from
scratch, adding latency to every playback start.

### Design decision — stated explicitly, per request

**Probing does not run inline during the filesystem scan (MAR-004/005).**
Running `ffprobe` synchronously per file during a scan would meaningfully
regress the scan-speed benchmark (the 48ms-on-6k-files result depends on
the scan doing nothing but `stat()` and batched inserts) — `ffprobe`
invocations are not free, and thousands of them would turn a sub-second
scan into a multi-minute one. Instead, probing happens as part of
MAR-024's enrichment pipeline, as its own batched step, decoupled from
the fast local scan. This also means **`ffprobe` becomes a required host
dependency starting at this task**, not at the transcoding task as
originally assumed — worth being explicit about, since it moves the
"single binary, zero-dependency deploy" tension earlier than previously
flagged.

### Description

1. Additive migration: `media_technical_info` (`media_item_id` FK,
   `UNIQUE(media_item_id)`, `container`, `video_codec`, `audio_codec`,
   `resolution_width`, `resolution_height`, `duration_seconds`,
   `created_at`, `updated_at`). Audio/subtitle *tracks* (there can be more
   than one per file) go in two further tables: `media_audio_tracks`
   (`media_item_id` FK, `track_index`, `codec`, `language` nullable,
   `channels` nullable) and `media_subtitle_tracks` (`media_item_id` FK,
   `track_index`, `codec`, `language` nullable) — not JSON blobs, so
   they're queryable (e.g. "find all items with an English subtitle
   track") without deserializing.
2. A probing function that shells out to `ffprobe` (same
   `Command::new`-with-explicit-args safety rule as the ffmpeg pipeline
   — no shell interpolation) and parses its JSON output into the schema
   above.

### Out of scope

- Calling this automatically from the scanner — explicitly rejected, see
  design decision
- Any transcoding decision logic itself — that's MAR-028's job, this
  task only supplies the data it needs

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: probing a real test media file (or a mocked
      `ffprobe` output fixture, if a real one isn't practical in CI)
      populates all three tables correctly, a file with multiple audio
      tracks stores all of them, re-probing updates rather than
      duplicates rows, a malformed/unprobeable file produces a named
      error rather than a panic
- [ ] `.agent/context.md` updated, explicitly documenting the new
      `ffprobe` host dependency and the "not inline with scanning"
      decision

### Key constraints from existing ADRs

- ADR-011, ADR-014, ADR-013
- Same command-construction safety rule MAR-028 (ffmpeg) already commits
  to — no shell string interpolation

### Dependencies

- MAR-003

---

## MAR-022: Favorites / watchlist

### Context

The "+ Add to Watchlist" button on the Home Dashboard hero and the Movie
Detail page — already designed, already prompted into Stitch — has no
backing data.

### Design decision

**`user_favorites` uses `ON DELETE CASCADE` on both FKs, unlike
`collections.owner_user_id`'s `RESTRICT`.** The reasoning is different
from collections: a collection has its own identity worth preserving
(a name, curated order) even if its owner is deleted, which is why
MAR-016 chose RESTRICT. A favorite is not an independent entity — it's
purely a marker with no identity of its own beyond the (user, item)
pair — so cascading it away when either side disappears loses nothing
worth preserving. Stated explicitly so the difference from collections'
FK choice reads as deliberate, not inconsistent.

### Description

1. Additive migration: `user_favorites` (`user_id` FK `ON DELETE
   CASCADE`, `media_item_id` FK `ON DELETE CASCADE`, `created_at`,
   `UNIQUE(user_id, media_item_id)`).
2. Repository module: `models/favorite.rs` — `add`, `remove` (idempotent),
   `list_for_user`, `is_favorited`.

### Out of scope

- Any HTTP endpoint — future task

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: add a favorite, duplicate add is rejected (or is a
      no-op — pick one and test it), remove is idempotent, list returns
      only the given user's favorites, deleting the user or the media
      item removes the favorite row without erroring (proving CASCADE)
- [ ] `.agent/context.md` updated with the CASCADE-vs-collections'-RESTRICT
      rationale above

### Key constraints from existing ADRs

- ADR-011: the CASCADE choice is deliberate and documented, contrasted
  explicitly with MAR-016's RESTRICT
- ADR-014, ADR-013

### Dependencies

- MAR-003

---

## MAR-023: Content rating field

### Context

Small, but a real blocker: MAR-034 (parental controls) needs something
to filter on, and nothing currently stores a content rating anywhere.

### Description

1. Additive migration: `media_metadata` gains one nullable column,
   `content_rating TEXT` (e.g. `"PG-13"`, `"TV-MA"`, `"NC-17"` — free-text,
   not an enum, since rating systems vary by provider/region and
   constraining it to a fixed set now would be guessing at scope this
   task doesn't need to solve).
2. Update `media_metadata.rs`'s insert/update repository functions to
   carry the new field through.

### Out of scope

- Any rating-based filtering logic — that's MAR-034's job; this task
  only makes the data storable
- Region-specific rating systems / normalization across providers — flag
  as unhandled, store whatever the provider returns verbatim

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: insert metadata with a content rating, round-trips
      correctly; insert without one, `NULL` round-trips correctly;
      existing tests for `media_metadata` still pass unmodified (proving
      this is a genuinely additive change)
- [ ] `.agent/context.md` updated

### Key constraints from existing ADRs

- ADR-014, ADR-013

### Dependencies

- MAR-003

---

## MAR-024: Metadata enrichment pipeline

### Context

This is the task that was missing entirely from the original plan — the
thing that actually uses the scanner (MAR-004/005) and the four metadata
providers (MAR-006-010) to turn a freshly-scanned, metadata-less
`media_item` into a fully populated one. Without it, everything built in
MAR-006 through MAR-023 has no caller. This is also where several open
design questions from earlier in the project — provider precedence,
ambiguous-match handling — finally need real answers instead of being
deferred.

### Description

1. **Filename/title parser.** Given a `media_item`'s path, extract a
   searchable query: for movies, a title + optional year (handling
   common conventions like `Movie.Name.2010.1080p.BluRay.x264-GROUP.mkv`
   as well as cleaner names like `Movie Name (2010).mkv`); for TV, a show
   name + season/episode numbers (`Show.Name.S01E02.mkv` and similar);
   for music, artist/album/track hints from path structure where
   available. This is real, nontrivial logic — budget for it accordingly,
   don't treat it as a one-line regex.
2. **NFO-first check.** Before any network call, check for a co-located
   `.nfo` file (MAR-010) and use `import()` if present — zero network
   cost, and respects metadata a user or another tool already curated.
3. **Provider search & match**, using the precedence decided below.
4. **Cache write** via MAR-011's upsert, plus population of every
   related table this task now has available: `tv_shows`/`tv_seasons`
   linkage (MAR-017) or `artists`/`albums` linkage (MAR-018) depending on
   library type, `genres` (MAR-019), cast/crew (MAR-020), and triggering
   MAR-021's technical probe.
5. **Rate-limit-aware orchestration** across a bulk run of potentially
   thousands of items — reuses each provider's own internal pacing
   (MusicBrainz's 1 req/sec in particular), plus an overall queue so a
   full-library enrichment run doesn't hammer TMDb/TVDb concurrently
   either.

### Design decisions — stated explicitly, per request

- **Provider precedence, by library type:**
  - **Movie libraries:** TMDb only for v1. TMDb's movie data is
    authoritative and complete enough that a fallback isn't needed for
    the common case; TVDb also covers movies but isn't necessary here.
  - **TV libraries:** **TVDb first, falling back to TMDb if TVDb has no
    match.** TVDb is TV-specialized with better episode-level
    granularity (it's built around the show/season/episode hierarchy
    MAR-017 now mirrors); TMDb's TV data is real but secondary. This is
    the reverse of what might seem obvious (TMDb was built first, MAR-007
    before MAR-008) — stated explicitly so it doesn't read as an
    oversight.
  - **Music libraries:** MusicBrainz only — it's the only music provider
    that exists, so there's no precedence to decide.
- **Ambiguous matches don't block enrichment.** When a provider's
  `search()` returns multiple plausible results (or raises
  `AmbiguousMatch`), v1 auto-selects the best-ranked result rather than
  stopping — there's no UI yet for a human to disambiguate interactively.
  The selection is recorded with a `needs_review` flag (an additive
  column on `media_metadata` or a small separate table — pick one and
  document it) so a future UI task can surface "confirm this match" to a
  user, rather than silently trusting every auto-pick forever.
- **Enrichment is a distinct operation from scanning, not automatically
  chained to it.** A scan (MAR-004/005) stays fast and local; enrichment
  is network-bound and slow by comparison. This task exposes enrichment
  as its own callable entry point — whether it runs automatically after
  every scan, on a schedule, or only on explicit request is a product/UX
  decision left to whichever future task adds the API trigger for it.
  Don't wire it to auto-run here.

### Out of scope

- Any HTTP endpoint triggering enrichment — a future task decides when/how
- Interactive match disambiguation UI — future, this task only flags for it
- Re-enrichment / refresh-on-schedule policy — explicit re-run only for now

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: filename parser correctly extracts title+year across
      several representative real-world naming conventions (list them
      explicitly in the test names, don't just test one clean case), a
      show filename correctly extracts show name + season + episode, an
      NFO-present item skips the network path entirely (verify via a
      mock provider that asserts it was never called), provider
      precedence is respected for both movie and TV libraries (a test
      forcing a TVDb miss and confirming TMDb gets tried as fallback for
      TV), an ambiguous match is auto-resolved and flagged
      `needs_review` rather than blocking, a full run against a
      MusicBrainz-backed library respects the 1 req/sec pacing (reusing
      the concurrency test pattern from MAR-009's fix), a successful
      match populates every related table (metadata, genre, cast,
      show/season or artist/album linkage, technical probe) in one
      coherent flow
- [ ] `.agent/context.md` updated with the parser's supported filename
      conventions, the provider precedence table above, and the
      `needs_review` flagging mechanism

### Key constraints from existing ADRs

- ADR-005: uses the pluggable provider trait as designed, doesn't
  special-case any one provider's shape into the orchestration logic
- ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-006, MAR-007, MAR-008, MAR-009 (all four providers)
- MAR-010 (NFO-first check)
- MAR-011 (cache write)
- MAR-017, MAR-018 (show/season and artist/album linkage)
- MAR-019, MAR-020 (genre, cast/crew)
- MAR-021 (technical probing)

---

- MAR-025: Playback session/resume state tracking
- MAR-026: Smart playlist logic
- MAR-027: Direct play streaming endpoint
- MAR-028: Software transcoding fallback (ffmpeg pipeline)
- MAR-029: Hardware transcoding integration (first backend)
- MAR-030: Subtitle extraction (embedded)
- MAR-031: Subtitle format conversion (WebVTT)
- MAR-032: Adaptive bitrate streaming (HLS)
- MAR-033: Authentication system
- MAR-034: Multi-user support + per-user libraries
- MAR-035: Parental controls
- MAR-036: Remote access (no vendor relay)
- MAR-037: Guest/public sharing links
- MAR-038: Web UI — library browsing
- MAR-039: Web UI — playback
- MAR-040: Web UI — admin/settings
- MAR-041: Public API documentation for third-party clients
- MAR-042: Chromecast casting support
- MAR-043: Docker packaging
- MAR-044: Single-binary build pipeline
- MAR-045: Donation/support page setup
- MAR-046: Contribution guidelines + open source licensing setup
- MAR-047: Benchmark suite (scan speed, idle RAM) vs Jellyfin

## Done
- MAR-001: Project scaffolding and repo structure
- MAR-002: Core configuration system
- MAR-003: SQLite schema design (media, users, libraries)
- MAR-003-1: Codify repository-pattern convention (ADR-014)
- MAR-004: File system scanner
- MAR-005: File change detection / incremental rescans
- MAR-006: Metadata provider interface (pluggable agents)
- MAR-007: TMDb integration
- MAR-008: TVDb integration
- MAR-009: MusicBrainz integration
- MAR-010: NFO file import/export
- MAR-011: Local metadata cache layer (upsert + optional find)
- MAR-012: Manual metadata override/editing (apply_override, clear_override, effective_metadata)
- MAR-013: API scaffolding (Axum, health, OpenAPI)
- MAR-014: Library browsing endpoints (list, detail, paginated items)
- MAR-015: Search endpoints (title substring search)
- MAR-016: Collections and playlists
