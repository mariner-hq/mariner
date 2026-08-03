# Codebase Context

Last updated: 2026-08-04

## Current state

**MAR-040 (2026-08-04): Single-binary build pipeline — shipped.**
`scripts/release.sh` builds per-target release binaries, packages versioned
tarballs (`dist/mariner-v<VERSION>-<TARGET>.tar.gz` — binary +
LICENSE-MIT/APACHE + README.txt), smoke-tests the host build by actually
running it, and writes release notes + checksums. Default target matrix:
host target + `x86_64-unknown-linux-musl` + `aarch64-unknown-linux-musl`
(musl targets skipped with a clear warning when no musl C toolchain —
`musl-tools` or `cross` — is present; `--targets` overrides). **Smoke
tests actually run the binary:** serve `/api/v1/health` (asserts
`{"status":"ok"}`), scan a fixture library via `mariner-bench` (same core
scanner, release profile), and verify the missing-ffmpeg startup path
fails with the plain-language banner. Artifacts: `SHA256SUMS.txt` +
per-artifact `.sha256`; `RELEASE_NOTES.md` from git log since the last
tag (MAR-100 owns the roadmap/changelog data source when it lands).
GPG signing deferred (needs a release-key decision). **ffmpeg/ffprobe are
a required separate install for the single-binary path, deliberately NOT
vendored** — licensing rationale: a GPL ffmpeg build would be
incompatible with Mariner's MIT/Apache-2.0 dual license (ADR-007,
MAR-042) for the bundle as a whole, and maintaining a custom LGPL-only
build is a real ongoing cost; Docker (MAR-039) remains the
batteries-included path. Enforced at startup: `crates/core/src/external.rs`
(`check_external_tools`) verifies ffmpeg+ffprobe on PATH and the binary
exits non-zero with a plain-language banner naming the missing tools
(before any request can hit a cryptic subprocess failure). The check is
sync, existence-based, injectable (`check_external_tools_in`), 7 tests.
Docs: `docs/single-binary.md` (decision, install, targets, artifact
naming, checksum verification, build prerequisites) + README section +
`docs/architecture.md` §9 startup-check note. **Also fixed a pre-existing
compile break at HEAD** (broken since MAR-038): `api/src/routes/stream.rs`
called `technical_info::find_optional_by_media_item_id` directly, but
core gates repo fns `pub(crate)` in production builds (ADR-023 — the API
reaches the repo layer only through services) — `cargo build --workspace`
was red. Fixed via `StreamService::technical_info` accessor; the stream
route now uses it. Verified: workspace check/clippy/fmt clean, new
external module tests green, release pipeline produced + smoke-tested the
host gnu artifact on this machine (musl targets skipped — no toolchain).
**ADR-029 codifies the two-path release/packaging decisions** (incl. the
ffmpeg-not-vendored rule and its licensing rationale) so future tasks take
releases/packaging/prod into consideration.

**MAR-039 (2026-08-04): Docker packaging — shipped.** Multi-stage `Dockerfile`
(rust:1-bookworm-slim builder → debian:bookworm-slim runtime), `.dockerignore`,
`docker-compose.yml` example, and a full deployment guide (`docs/docker.md`).
**Image contents:** the `mariner` binary (SQLite statically linked — no system C
libs needed at build or runtime), **ffmpeg+ffprobe bundled from Debian's `ffmpeg`
package** (MAR-021/028/029/030 — resolved from PATH at runtime, the container
must carry them, never assumed on host), ca-certificates, curl (HEALTHCHECK),
non-root `mariner` user (uid 1000). One image, no variant matrix (software
transcode always available; NVENC opt-in via GPU passthrough at runtime per
MAR-029's startup-detection). **Volume conventions:** media mounted `:ro`;
`/app/data` covers all three writable defaults (SQLite `./data/mariner.db`,
subtitle cache `./data/subtitles`, HLS cache `./data/hls`) — one mount;
bind mounts must be writable by uid 1000, named volumes need nothing.
**Config surface:** standard MARINER_* env vars only (no Docker-specific
mechanism); optional config file at `/app/mariner.toml` or explicit path arg.
**GPU:** hardware transcoding requires the host NVIDIA Container Toolkit +
`video` capability passthrough — documented (incl. `ffmpeg -encoders | grep
nvenc` self-check), never silently assumed. Compose example sets
`MARINER_SERVER__TRUSTED_PROXIES=172.17.0.1` — exactly the remote-access
doc's Docker bridge gateway guidance. **Known v1 limit (documented):** no
scan trigger exists yet, so a fresh container has an empty library — the
scan→enrich→stream flow is exercised by tests/bench on the host, not in the
container. Verify: `docker build -t mariner .` + container smoke test
(health, ffmpeg/ffprobe, transcode) + `bash scripts/verify.sh` — all green.

**MAR-038 (2026-08-03): Public API documentation for third-party clients — shipped.**
Every shipped endpoint is now registered in the `ApiDoc` (utoipa) compile-time
OpenAPI spec: auth (login/logout/register/me/pin-override/OIDC login+callback),
users (CRUD + library grants), streaming (direct-play/transcode stream + HLS
session start + HLS segment serving). Schemas for every request/response body
are registered. Three new OpenAPI tags: `auth`, `users`, `streaming`.

**Versioning stance:** additive-only within `/api/v1`. New endpoints, new
optional fields on response objects, and new query parameters are allowed
without a version bump. Removing or changing the meaning of an existing field
is a breaking change requiring a new version prefix. The versioning stance and
auth flow (cookie handling, 401-vs-403 distinction, session lifecycle) are
documented centrally in `docs/api-getting-started.md` — a worked cold-start
guide for third-party client authors covering list → browse → stream.

**MAR-036 (2026-08-03): Guest sharing — shipped.** Admin-issued, signed,
time-limited share tokens scoped to **exactly one library or one media item**;
revocation is independent of natural expiry. Schema: `share_tokens` (migration
`20260803000001_share_tokens.sql`): `token` UUID-v4 PK, `scope_type`
CHECK('library'|'item'), `library_id`/`item_id` (schema CHECK: exactly one set
for the scope), `created_by` FK→users (CASCADE), `created_at`, `expires_at`
(NULL = never), `revoked_at` (NULL = active). Scope FKs use ON DELETE RESTRICT
(no silent token invalidation). Model: `models/share_token/` (ADR-023 facade;
`ShareScope` enum with sqlx Type/Decode — same pattern as `SubtitleSource`;
`find_by_token` deliberately returns expired/revoked rows — validity is
`ShareService`'s job so **revocation-vs-expiry stays distinguishable**). New
`ModelError` variants: `ShareTokenNotFound` / `ShareTokenExpired` /
`ShareTokenRevoked` → 401 (distinct messages), `ShareTokenScopeMismatch` → 403.
Service: `services/share.rs` (`ShareService`, ADR-027) — create (validates
library/item exists; `expires_in_seconds ≥ 60` floor, 422), list-by-admin
(newest first, includes revoked/expired), revoke (idempotent), `validate`
(token fresh per request), `resolve_library` (library scope), and
`validate_scope_for_item` / `resolve_item` (item scope: library token covers
items in its library via a single-column `media_item::find_library_id`;
item token covers exactly its item — never the containing library). The
guest routes use the **no-fetch** `validate_scope_for_item` (round-2 review:
`get_share_item` was fetching the bare row twice) then fetch/enrich
themselves; `resolve_item` = `validate_scope_for_item` + row fetch for
callers that need it. RESTRICT scope FKs mean a token-pinned item/library
cannot be hard-deleted — the realistic "gone" state is the scanner's
`missing_since` soft-delete. Admin routes:
`GET/POST /api/v1/share-tokens`, `DELETE /api/v1/share-tokens/{token}`
(admin-only, MAR-033 role gates issuance). Guest routes (no session — the
token IS the credential): `GET /api/v1/share/{token}` (scope summary),
`GET /api/v1/share/{token}/items` (paginated library items; **item tokens →
403**, MAR-036 acceptance criterion), `GET /api/v1/share/{token}/items/{id}`
(item detail, scope-checked), `GET/HEAD /api/v1/share/{token}/items/{id}/stream`
(direct play + optional transcode profile via the new shared
`stream::serve_media` helper — extracted so the authenticated and guest
stream routes share one file-serving path). **Guest streams create NO playback
session and publish NO `StreamStarted` event** (per-user tables never apply to
guest access). Guests carry no content restriction — the token scope IS the
access control. Known v1 limits (documented): no guest HLS/subtitles; tokens
ride in the URL path so request logs record them. Verify: fmt, clippy
`-D warnings`, `cargo test --workspace` — **917 tests** (api 202 / mariner 6 /
bench 3 / core 703 / 3 doc) all green.

**MAR-034 (2026-08-03): Parental controls — production-hardened.** Per-user
max content rating + PIN-gated session override. Schema: `users.max_content_rating
TEXT` (NULL = unrestricted), `users.pin_hash TEXT` (Argon2id PHC — never
cleartext), `users.pin_failed_attempts`/`users.pin_locked_until` (brute-force
lockout), and `sessions.pin_override_expires_at INTEGER` (migration
`20260802000005_parental_controls.sql`). **Rating ordering** lives in
`crates/core/src/parental.rs` (`RATING_LEVELS`, 1–5: G/TV-Y/TV-Y7/TV-G →
PG/TV-PG → PG-13/TV-14 → R/TV-MA → NC-17) — the single source of truth;
unknown ratings (regional systems) are treated as **exceeding any max**
(conservative), NULL-rating items pass (nothing to enforce); both documented
v1 policies. **Every content surface is now enforced** — none of the earlier
"known gap" remains:
- **Listings (SQL pushdown via `media_metadata::push_content_rating_filter`,
  in the `media_metadata` repo per ADR-014):** browse (library/genre/person
  listings + counts), search, smart playlists, collections items, favorites,
  continue-watching, show/season items, artist/album items — pagination totals
  all reflect the filter.
- **Single-item surfaces (`services/parental.rs` shared check
  `assert_item_viewable` → `ContentRestriction::allows`, 404 semantics):**
  item detail, stream (direct play), HLS session start, subtitles (list +
  serve), technical-info, playback-state (GET/PUT), next-up (restricted next
  episode → 204, as if the show ended), enrichment trigger, metadata-override
  read/apply/clear, and favorite/collection **add** membership (closes the
  sequential-ID enumeration vector).
  `assert_item_viewable` emits a `tracing::debug!` (item_id + max_rating) when
  it blocks — operators can distinguish restricted from genuinely-missing items
  (both surface as 404).
- **Detail counts** (library/genre/show) reflect the filtered totals;
  aggregate LIST-page counts (`/libraries`, `/genres`, `/people`, all-shows,
  all-artists) are deliberately unfiltered (metadata, not content).
`ContentRestriction::for_session(user, pin_override_active)` resolves the
effective restriction per request; `BrowseService::get_item` uses `allows()`.
**PIN override** (`POST /api/v1/auth/pin-override`): verifies the 4–8 digit
PIN against `users.pin_hash` (UserService owns hash/verify/validation),
then sets `sessions.pin_override_expires_at = sessions.expires_at` —
session-scoped, dies with the session (wrong PIN → 401 `InvalidPin`; no
restriction/PIN configured → 422). **Lockout (production hardening):** after
`MAX_PIN_ATTEMPTS`=5 consecutive wrong attempts the PIN is locked per-account
(not per-session — re-login cannot reset) for `DEFAULT_PIN_LOCKOUT_SECONDS`=300s
→ 429 `PinLocked { retry_after_seconds }`; successful entry resets the counter;
lock expiry is checked on the next attempt. The middleware `validate_session`
returns `ValidatedSession { user, pin_override_active }` and `AuthUser` carries
`pin_override_active`, so enforcement needs no extra query per request. Admin
surface: **`PUT /api/v1/users/{id}`** (admin-only, full-replace: display_name /
is_admin / max_content_rating (unknown rating → 422) / pin (4–8 digits → 422
otherwise; hashed)). `UserResponse` exposes `max_content_rating`; hashes never
exposed. **Route-syntax bug fixed:** `routes/users.rs` used `{id}` (axum 0.8
syntax) on axum 0.7 — get/delete/library routes were silently dead; now `:id`
like every other router. **Known v1 gap (documented):** aggregate LIST-page
counts are unfiltered (metadata, not content); PIN lockout has no admin
manual-unlock surface (it self-heals after the window). Verify: fmt, clippy
`-D warnings`, `bash scripts/verify.sh` — **872 tests** (api 185 / mariner 6 /
bench 3 / core 675 / 3 doc) all green.

**MAR-032/033 (2026-08-02): Authentication and multi-user system.**
Server-side session-based auth (not JWT — MAR-032 design decision):
login/logout endpoints, session tokens stored in a `sessions` SQLite table,
validated per-request via an Axum `AuthUser` extractor middleware.
Password hashing via Argon2id (PHC-format strings), min 8 chars.
First-run admin registration (`POST /api/v1/auth/register`) closes after
the first account is created. Login/logout at `POST /api/v1/auth/login`
and `/logout`; `GET /api/v1/auth/me` returns the authenticated user.
Session cookies (`mariner_session`, HttpOnly; Secure; SameSite=Lax) are
set automatically on login/register. Logout destroys only the current
session (session token stored in `AuthUser`).

Multi-user (MAR-033): two-role model — admin and standard user. Admin
endpoints: `GET/POST /api/v1/users` (list+create), `GET/PUT/DELETE
/api/v1/users/{id}` (read+profile+parental update, delete), `GET/PUT
/api/v1/users/{id}/libraries`
(library access grants). Standard users cannot create accounts or manage
libraries (403). New standard users default to zero libraries (default-deny).
Library access is stored in a `user_libraries` link table.

Config: `[auth] session_expiry_hours` (default 72h, env var
`MARINER_AUTH__SESSION_EXPIRY_HOURS`). Wired through to `AuthService` via
`with_expiry(pool, seconds)` constructor. Background cleanup task removes
expired sessions hourly.

**Review follow-up (2026-08-02):** All content routes now require
`AuthUser` — every endpoint in libraries, items, genres, people, search,
smart_playlists, stream (direct-play + transcode + HLS), subtitles,
collections, favorites, overrides, technical-info, shows, music, playback
state, and enrichment is protected. Streaming routes (`stream.rs`, `hls.rs`)
now use the authenticated user ID instead of `ensure_default_owner()` for
playback sessions. `AuthUser` stores the session token for targeted logout.
Passwords enforced at 8+ chars via `validate_password()`. Cookie includes
`Secure` flag.

New crates/deps: `argon2` (password hashing), `password-hash` + `rand_core`
(pub deps). New services: `AuthService` (session lifecycle, cleanup,
configurable expiry), `UserService` (account CRUD, password hash/verify/policy,
library grants). New middleware: `AuthUser` / `OptionalAuthUser` Axum
extractors (cookie-based). New API routes: `auth` (login/logout/register/me),
`users` (CRUD + libraries). New DB tables: `sessions` (token PK, user_id FK,
expires_at), `user_libraries` (user_id, library_id PK). New `ModelError`
variants: `InvalidCredentials` (401, no username enumeration),
`RegistrationClosed` (403), `InsufficientPermissions` (403).
Verify: fmt, clippy `-D warnings`, `bash scripts/verify.sh` — **621 tests**
all green.

Cargo workspace, four member crates:

```
crates/core/       — package `mariner-core`, config, domain models, scanner,
                     metadata providers (TMDb, TVDb, MusicBrainz), NFO I/O
crates/api/        — Axum HTTP layer: router, handlers, DTOs, error mapping,
                     OpenAPI spec, CORS + tracing middleware
crates/mariner/    — binary crate, opens SQLite DB, applies migrations on startup
crates/mariner-bench/— bench harness, 127k files/sec throughput (6 193 files / 48ms)
```

**MAR-030 (2026-08-02): Subtitle tracks — discovery, on-demand extraction,
WebVTT conversion, and serving.** `subtitles` table (migration
`20260802000001_subtitles.sql`): one row per discoverable track — embedded
streams (probed via ffprobe, incl. forced/default dispositions) and co-located
sidecar `.srt`/`.ass`/`.vtt` files. **On-demand pipeline, never in
scan/enrichment** (same reasoning as MAR-021's probe): first `GET
/items/{id}/subtitles` runs discovery (ffprobe + parent-dir sidecar scan,
cached in the DB — runs once per item, serialized per item via a per-item
async lock so concurrent first requests can't double-spawn ffprobe;
verified by a 5-way concurrent `list()` regression test); first serve of a
track extracts embedded streams to standalone files (ffmpeg) and converts
SRT/ASS → WebVTT (ffmpeg), both cached under `subtitles.cache_dir`
(default `./data/subtitles`, `[subtitles]` config section +
`MARINER_SUBTITLES__CACHE_DIR`, covered by
`test_example_toml_structure`/`test_subtitles_env_var`/`MARINER_ENV_VARS`).
Native-VTT sources are served as-is — ffmpeg is never invoked for them
(verified by call-count tests). **Sidecar naming conventions (v1):** exact stem
(`Movie.srt` next to `Movie.mkv`), optional language suffix
(`Movie.en.srt` / `Movie.fre.ass`) and optional `forced` marker
(`Movie.en.forced.srt`). Language parsing is best-effort: full ISO 639-1
two-letter set + curated common three-letter codes, case-insensitive,
lowercased for storage; **an unrecognized suffix is stored with `NULL`
language, never guessed** (unit-tested). **ASS styling is lossy-converted** to
WebVTT (positions/colors not preserved) — a documented v1 limitation; the
conversion test asserts content correctness, not styling fidelity. Bitmap
formats (e.g. `hdmv_pgs_subtitle`) are listed with their raw codec but serve
fails with 422 `UnsupportedFormat`. **ffmpeg stream selection uses `-map
0:{absolute_index}`** (not `0:s:N`, which counts per-type ordinals and selects
the wrong stream when another type precedes the target — verified against
ffmpeg 8.0.1). Subprocess layer: `crates/core/src/subtitles.rs`
(`SubtitleRunner` trait, default `FfmpegSubtitleRunner`, injectable;
`StubSubtitleRunner` behind `test-utils`; pure helpers for format
mapping/stem matching/ffprobe JSON parsing — all unit-tested; real-binary
tests skip gracefully when ffprobe/ffmpeg are absent). Service:
`services/subtitle.rs` (`SubtitleService`, ADR-027 — discovery/extract/convert
caching, semaphore-gated ffmpeg jobs). Model: `models/subtitle/` (ADR-023
facade; `SubtitleSource` enum with sqlx Type/Decode; `SubtitleNotFound` +
`InvalidSubtitleSource` added to `ModelError`). API: `GET
/api/v1/items/{id}/subtitles` (list — triggers discovery) and `GET
/api/v1/items/{id}/subtitles/{track_id}` (serve VTT; `text/vtt; charset=utf-8`,
`Cache-Control: public, max-age=86400`; no file-path leakage in the DTO —
server-side `file_path`/`converted_path` stay internal). Errors map:
not-found → 404, unsupported format → 422, runner/DB/IO → 500. Verify: fmt,
clippy `-D warnings`, `cargo test --workspace` — **731 tests** (api 143 /
mariner 6 / bench 3 / core 576 / 3 doc) all green.

**MAR-031 (2026-08-02): HLS adaptive-bitrate streaming.** New `[hls]` config
section: `cache_dir` (default `./data/hls`), `segment_ttl_seconds` (default
3600). Env vars `MARINER_HLS__CACHE_DIR` / `MARINER_HLS__SEGMENT_TTL_SECONDS`
(registered in `MARINER_ENV_VARS`). **Fixed rendition ladder (v1):** 1080p
(1920×1080, 5000 kbps), 720p (1280×720, 2800 kbps), 480p (854×480, 1400 kbps);
tiers capped at source resolution (no upscaling). **HLS module:**
`crates/core/src/hls.rs` — `RenditionTier`, `RENDITION_LADDER`, `active_tiers()`
(tier capping), `start_hls_transcode()` (single ffmpeg with
`-filter_complex` split+scale, `-var_stream_map`, `-f hls` segmented output),
`HlsTranscodeHandle` (child process, Drop=kills), `create_session_dir()`,
`cleanup_expired()` (TTL-based directory removal verified by asserting file
removal), `touch_session_dir()` (mtime bump on access). Encoder mappings
(`video_encoder_for`, `audio_encoder_for`, `nvenc_video_encoder_for`,
`container_args`, `build_extra_flags`) made `pub(crate)` in `TranscodeService`
so HLS reuses MAR-028/029's codec selection. **HlsService:**
`crates/core/src/services/hls.rs` (ADR-027) — session orchestration, semaphore
gating (max 1 concurrent), NVENC-aware encoder selection, background ffmpeg
wait+log task. **API:** `GET /api/v1/items/{id}/hls` (start session, returns
`{session_id, master_playlist_url, active_tiers}`, creates playback session +
publishes `StreamStarted`), `GET/HEAD /api/v1/hls/{session_id}/*path` (serve
`.m3u8` → `application/vnd.apple.mpegurl` with `no-cache`, `.ts` → `video/mp2t`
with `max-age=300`; path-traversal prevention via canonicalize+prefix check;
mtime touch on access). **Binary:** HLS cache dir created on startup, NVENC
detection threaded to both transcode + HLS services, background cleanup task
(spawned, runs every `segment_ttl/2` seconds). **Integration test:**
`hls_transcode_produces_segments_and_master_playlist` — generates a real test
video via ffmpeg, runs HLS transcode, verifies master playlist (valid M3U8
with `#EXT-X-STREAM-INF`), variant playlists, and `.ts` segments exist on
disk; skips when ffmpeg is absent. Verify: fmt, clippy `-D warnings`,
`bash scripts/verify.sh` — all green.

**Agent harness location (2026-08-01):** `.agent/` merged into `.agents/` —
`context.md`, `decisions.md`, `tasks.md` now sit alongside `skills/`; all
references (AGENTS.md, README, migrations, scripts, nour-review skill) updated.

**Full verification pass (2026-08-01):** fmt, `cargo check --all-targets`,
clippy `-D warnings`, explicit `-D dead_code`, 523 tests (api 76 / mariner 6 /
bench 3 / core 438), rustdoc with `-D warnings`. Fixed six broken intra-doc
links: qualified `ProviderError::ProviderFailure`, `EnrichmentService::enrich_item`,
`ItemResponse::from_item`; plain code spans for private `walker` and api-crate
`AppState`; escaped `[OPTIONS]` in mariner-bench usage docs.

**MAR-026 verification (2026-08-01):** fmt, `cargo check --workspace`,
`cargo clippy --workspace --all-targets -- -D warnings` — all clean;
`cargo test --workspace` — **556 tests** (api 85 / mariner 6 / bench 3 /
core 459), all passing.

**MAR-026 review follow-up (2026-08-01):** Fixed title rule trimming
inconsistency — `validate_and_normalize` now trims leading/trailing
whitespace from title values (consistent with genre and library-type
normalization). Added two service-level tests:
`title_rule_trims_whitespace` and `title_rule_rejects_empty_after_trim`.

**API exposure pass (2026-08-02):** Shipped 33 endpoints closing the deferred
API gaps from MAR-012/016/017/018/021/022/024/025 — collections CRUD +
membership, favorites + `ItemResponse.favorited` on every listing, metadata
override endpoints, technical-info reads, shows/seasons and artists/albums
browse paths, playback-state/continue-watching/next-up, and a single-item
enrichment trigger. Verification: fmt, clippy `-D warnings`, `cargo test
--workspace` — **580 tests** (api 109 / mariner 6 / bench 3 / core 459 +
3 doc), `bash scripts/verify.sh` all green. **Sub-router convention adopted**
(recorded in `docs/api-endpoint-roadmap.md` §6): every route module exposes
`pub fn router() -> Router<AppState>` registering full `/api/v1/...` paths;
`routes/mod.rs` composes via `merge`; `create_router` merges (no double
prefix). Shared pagination moved to `routes/pagination.rs`. New services:
`CollectionService`, `FavoriteService`, `OverrideService` (`services/overrides.rs`),
`ShowService`, `MusicService`; `PlaybackService` + `Option<EnrichmentService>`
now in `AppState` with `FromRef`. `ApiError` gained `ServiceUnavailable` (503)
and `ModelError::PlaybackStateNotFound` → 404. The library-wide enrichment
endpoint and the scan-trigger remain deferred (bulk job/progress channel and
library↔path model respectively — roadmap §3).

**Event + endpoint-lifecycle logging pass (2026-08-02):** `LoggingSubscriber` (`crates/api/src/events.rs`) now downcasts every event and logs structured, event-specific fields instead of a generic Debug dump: `LibraryScanned` (full report + warn per scan issue), `ItemMetadataUpdated` (item/provider), `StreamStarted` (user/item/position), and `BulkEnrichmentProgress`/`ProbeBatchProgress` (debug ticks, info on the final tick `done==total`). All five events verified to be published correctly at their single call sites (scanner `scan_library`, enrichment `enrich_item`/`enrich_library`, `ProbeService::probe_batch`, stream route). **Known wiring gap (not a bug):** the scanner is not yet wired into the running binary (scan endpoint deferred pending library↔path mapping, roadmap MAR-056), so `LibraryScanned` cannot fire in production today — only via bench/tests. Service-level logs added for state changes with no event of their own: `CollectionService` (create/rename/delete/add/remove/reorder), `FavoriteService` (add/remove), `OverrideService` (apply/clear), `SmartPlaylistService` (create/update/delete) — all info, inside the request span; `PlaybackService::update_position` logs debug (players call it every ~10s); per-failure warns added to `enrich_library` and `probe_batch` (item/path/reason); transcode-decision info log in the stream route. Repo/DB layers intentionally uncovered by new logs — sqlx already logs every query at debug. Dockerfile + .dockerignore removed (dockerisation is its own upcoming task). Verify: fmt, clippy -D warnings, `bash scripts/verify.sh` — 665 tests all green; runtime smoke-verified (collection create/delete logs in-span).

**Review-response fixes (2026-08-02, nour-review on the logging passes):** 8 new capture-based tests for `LoggingSubscriber` (`crates/api/src/events.rs` tests — thread-local fmt subscriber writing to a buffer via a custom `MakeWriter`, `current_thread` flavor): every event type's structured fields, scan-issue warn path, progress debug→info promotion (intermediate invisible at info, visible at debug, final at info), and the generic fallback for unknown events. `StreamStarted` log now includes `position_seconds`. TraceLayer `on_response` suppresses the info completion line for 5xx — `new_for_http` uses `ServerErrorsAsFailures`, so every 5xx already fires `on_failure` (warn with status); a server error is now one warn + the error mapping's detail line instead of info+warn+error. `tracing-subscriber` added to api dev-dependencies for the capture tests. Review items NOT changed (with reasons): `update_position` log already only fires for `PositionUpdate::Saved` (BelowFloor returns earlier — review misread); progress-log helper unification deferred (2 call sites); sync `create_dir_all` at startup left as-is (runs before the server serves anything). Verify: fmt, clippy -D warnings, `bash scripts/verify.sh` — 673 tests (api 130 / core 531 / mariner 6 / bench 3 / 3 doc) all green.

**Logging pass (2026-08-02):** `Config::log_level` is now actually wired into tracing init (it was parsed but never consumed — `RUST_LOG` still wins when set). New config: `[logging] format = "text"|"json"` (default text; JSON = one structured object per line, for Docker/log collectors) and `logging.file` (optional path — logs ALSO go there with daily rotation `mariner.<date>.log` via tracing-appender; parent dir auto-created; graceful stderr-only fallback on failure). Env vars `MARINER_LOGGING__FORMAT` / `MARINER_LOGGING__FILE` (registered in `MARINER_ENV_VARS`, covered by `test_example_toml_structure` + new `test_logging_env_vars` + `test_env_var_invalid_log_format_returns_error`). API request logging upgraded: `TraceLayer` now creates an info-level `http_request` span (request_id, method, path) + `request completed` info event (status, latency_ms) + `request failed` warn; every request gets a UUID `x-request-id` (`SetRequestIdLayer`/`MakeRequestUuid`) propagated to the response header (`PropagateRequestIdLayer`) so curl output correlates with log lines (tower-http features += request-id, util; CORS now composed in the same ServiceBuilder stack). Verify: fmt, clippy -D warnings, `bash scripts/verify.sh` — 665 tests (api 122 / core 531 / mariner 6 / bench 3 / 3 doc) all green; runtime smoke-verified: startup logs, per-request logs, request-id correlation, JSON mode, file rotation, `MARINER_LOG_LEVEL=debug` now effective.

**ADR-020 enforcement state (2026-07-31):** Param structs exist only for
functions genuinely beyond the ADR's 3-param guideline (e.g. `ScanLibraryParams`,
`SearchByTitle`, `FindPaginated`, scanner internals). The over-strict conversions
from commit `8a634a6` (10 structs on 3-param functions: `FindByPathAndLibrary`,
`MarkMissing`, `MarkMissingBatch`, `CountSearchByTitle`, `FindOverride`,
`ClearOverride`, `DeleteOverrideParams`, `UpdateCollectionName`,
`RemoveCollectionItem`, `ReorderItems`) were reverted. Remaining param structs at
the 4-param borderline (`UpdateLibrary`, `UpdateUser`, `UpdateOverrideParams`,
`ApplyOverride`, `UpdateItemPosition`, `UpdateSizeMtime`, `UpsertMetadata`,
`PaginatedItemsParams`, provider test configs) are kept. See
`docs/adr-compliance-plan.md` for the full ADR-021–027 roadmap.

**ADR-024 state (2026-07-31):** Entity IDs are newtype wrappers in
`crates/core/src/domain.rs` (exported from `mariner_core`): `LibraryId`,
`ItemId`, `UserId`, `CollectionId`, `GenreId`, `PersonId`, `ShowId`,
`SeasonId`, `ArtistId`, `AlbumId`. Each is a `Copy` wrapper over `i64` with
`From<i64>` / `Display` / `as_i64()` and sqlx Type/Encode/Decode impls
(defined via the `id_type!` macro). Every model struct, repository signature,
scanner path, and API handler now uses them; DTOs stay `i64` and convert at
the boundary via `as_i64()`. Deliberately NOT newtyped: join-row PKs
(`CollectionItem.id`, `MediaItemGenre.id`, `MediaItemCast.id`,
`MediaItemCrew.id`) and table PKs without domain meaning (`MediaMetadata.id`,
`MetadataOverride.id`).

**Service layer (ADR-021/022/027, 2026-08-01):** `crates/core/src/services/`
— `BrowseService`, `LibraryService`, `GenreService`, `PersonService`,
`SearchService`, **`SmartPlaylistService`** (MAR-026 — playlist CRUD + read-time evaluation; owns rule validation/normalization and the stored-rules→typed parse; reuses `PlaybackService::ensure_default_owner` for owner attribution), **`PlaybackService`** (MAR-025 — position upserts, continue-watching, TV next-up; owns the `COMPLETION_THRESHOLD`=0.95 / `IGNORE_FLOOR`=0.05 business rules and the default owner account), and **`EnrichmentService`** (MAR-024 — metadata enrichment
pipeline: NFO-first check, provider search/fetch with precedence rules,
metadata write, linked-table population, technical probing, event publishing).
**Added 2026-08-02:** `CollectionService` (collections CRUD + membership,
idempotent duplicate adds), `FavoriteService` (watchlist, idempotent toggles),
`OverrideService` in `services/overrides.rs` (manual metadata overrides),
`ShowService` (shows → seasons → episodes), `MusicService` (artists → albums →
tracks), **`StreamService`** (MAR-027 — direct-play streaming: item lookup,
missing-file guard, content-type resolution via extension-then-probe-then-octet
fallback, RFC 7233 Range-header parsing; file I/O stays in the API handler),
and **`TranscodeService`** (MAR-028 — software transcoding: capability-decision
layer comparing probed source codecs against a client's target profile;
ffmpeg subprocess orchestration via injectable `TranscodeRunner` trait;
real-time stdout streaming with kill-on-disconnect via `TranscodeSession::Drop`).
`BrowseService` gained `get_technical_info` and `get_items_in_order`;
the shared `enrich_items` helper now batch-stamps `favorited` on every listing
via `favorite::find_favorited_item_ids` (one bounded `IN` query per page for
the default owner).
`ServiceError` wraps `ModelError`, `ProviderError`, and `EnrichmentError`.
`AppState` holds one service per capability; handlers extract via `FromRef`
(including `PlaybackService`, `StreamService`, `TranscodeService`, and
`Option<EnrichmentService>` — the latter is `None` until `with_enrichment` is
called).

**Technical probing (MAR-021, 2026-08-01):** `crates/core/src/probe.rs` —
`probe_file(path)` shells out to `ffprobe` with explicit argument vectors (no
shell string interpolation) and parses its JSON into `ProbedTechnicalInfo`.
`models/technical_info/` stores results via `store_probe_result` (summary
upsert + track replacement, single transaction). **`ffprobe` is a required host
dependency.** Probing is orchestrated by a dedicated service,
`crates/core/src/services/probe.rs` (`ProbeService`, ADR-027), which runs as
Phase 2 of `enrich_library` — a parallel batch (semaphore of 8 concurrent
spawns, 30s per-probe timeout) over every processed item, decoupled from
metadata success (2026-08-01: a metadata miss does not skip the probe).
Probe-if-missing: items with fresh probe data (stored `updated_at` ≥ file
`mtime`) are skipped on re-runs, so bulk re-runs don't re-spawn ffprobe per
item. The probe executable is injectable via the `ProbeRunner` trait (default
`FfprobeRunner`) so tests don't need ffprobe on PATH. Probe outcomes are
counted in `ProbeBatchReport` (`probed` / `already_fresh` / `failed` /
per-file `failures: Vec<ProbeFailure>` with path + reason) and
rolled into `EnrichmentReport` (`items_probed` / `probe_failed` /
`probe_failures` / `probe_elapsed`). `ProbeBatchProgress` domain events
(ADR-025) are published
by `ProbeService` when an `EventBus` is attached, giving subscribers live
probe-phase progress.

**Module encapsulation (ADR-023, 2026-07-31):** Every model is now a
subdirectory with the plan's primary facade structure — `models/<name>/`
with `mod.rs` (facade: `mod model; mod repo; pub use model::*;` + cfg'd
repo re-export + the `#[cfg(test)] mod tests`), `model.rs` (data types
only), and `repo.rs` (repository functions). The repo layer is
crate-internal: `pub(crate) use repo::*` in production (API crate cannot
import repos; services are the only path) and `pub use repo::*` when the
`test-utils` feature is on (ADR-018 — the api/bench/mariner test builds
re-open them; mariner and mariner-bench Cargo.tomls enable the feature
accordingly). Types re-exported by `models/mod.rs` stay public in
`model.rs`; private helpers (e.g. `validate_override_value`,
`build_effective`, `GenreJoin`, `BATCH_CHUNK_SIZE`) live in `repo.rs`.
The scanner became a directory too: `scanner/mod.rs` (facade re-exporting
`ScannerService`/`ScanError`/`ScanReport`/`ScanIssue`), `scanner/service.rs`
(`ScannerService` owns the pool — `scan_library(&self, library, root_path)`;
`ScanLibraryParams` dropped, now 2 params per ADR-020), and
`scanner/walker.rs` (private walk internals: `walk_directory`,
`handle_entry`/`handle_file`, `ScannedFile`). Bench updated to
`ScannerService::new(pool.clone()).scan_library(...)`.

**Constructors (ADR-026, 2026-07-31):** The creation-input types
`NewMediaItem`, `NewMediaMetadata`, `NewCollection` have private fields +
`pub(crate)` accessors (repo layers bind through them) and builders
(`NewMediaItem::builder()` etc.) whose `build()` requires every non-optional
field and rejects empty `path`/`title`/`name` via `ModelError::InvalidModel`
(API maps it to 422). `EffectiveMetadata` and `MediaMetadata` also expose
builders; their fields stay `pub` (computed read model / DB row snapshot
respectively — no app-side construction of invalid values is possible).
`build_effective` (metadata_override repo) and the scanner's insert path are
the production builder call sites; all ~80 test literals were converted to
builder chains. `collection::insert` now binds its own `updated_at` (was
reusing `created_at`). No builders for join-row inputs (`NewCollectionItem`,
`NewMediaItemGenre/Cast/Crew`) or `UpdateMediaMetadata`/`*Params` plumbing.

**Domain events (ADR-025, 2026-08-01):** `crates/core/src/events.rs`
(`mariner_core::events`) — `DomainEvent` trait (`Any + Debug + Send + Sync`,
`event_name()` + `as_any()`), `EventSubscriber` trait (`#[async_trait]`,
`interested_in`/`handle`), and `EventBus` (subscribers as `Arc<dyn …>` so the
bus is Clone; `subscribe(impl EventSubscriber)`, `async publish`,
`subscriber_count`). Events: `LibraryScanned`, `ItemMetadataUpdated`,
`BulkEnrichmentProgress`, `ProbeBatchProgress`, and **`StreamStarted`**
(MAR-027 — published by streaming handler after session creation). `AppState` holds a shared
`EventBus` and registers `api::events::LoggingSubscriber` at construction.

**Review skill (2026-07-31):** `.agents/skills/nour-review/SKILL.md` gained a
sixth, binary criterion — ADR Compliance (Yes/No). Reviews verify changes
against every ADR in `.agents/decisions.md` (Phase 4 step 5); a No verdict is a
blocking Must Fix and is a gate, not part of the weighted score.

**Metadata enrichment (MAR-024, 2026-08-01):** `EnrichmentService` in
`crates/core/src/services/enrichment.rs` — the central use case that turns
freshly-scanned media items into fully-populated ones. Key design points:

- **NFO-first:** Before any network call, checks for a co-located `.nfo` file
  via `crate::metadata::nfo_path_for` and imports it if present — zero network
  cost, respects pre-curated metadata.
- **Provider precedence by library type:**
  | Library | Primary | Fallback |
  |---|---|---|
  | Movie | TMDb only | — |
  | TV | TVDb first | TMDb if TVDb has no match |
  | Music | MusicBrainz only | — |
- **Ambiguous match handling:** When `search()` returns multiple results, v1
  auto-selects the best-ranked (first) result. Year-based disambiguation is
  attempted when the filename parser extracts a year. The selection is recorded
  via the `needs_review` flag on `media_metadata` (additive column, migration
  `20260801000002_needs_review.sql`).
- **Rate-limit queue:** `EnrichmentQueue` wraps a `tokio::sync::Semaphore`
  (default concurrency=1) that serialises enrichment calls. The semaphore is
  acquired inside `enrich_item` around network I/O (`resolve_metadata_by_path`)
  so both direct calls and `enrich_library` benefit from throttling. Each
  provider's own internal pacing (MusicBrainz's 1 req/s) runs inside the slot.
- **Transaction boundaries:** All DB writes inside `enrich_item` happen within
  a single `BEGIN/COMMIT` — a crash mid-enrichment rolls back, leaving no
  partial state (metadata written but no cast, etc.).
- **Clear-before-write re-enrichment:** Genre, cast, and crew write helpers
  issue `DELETE FROM media_item_genres/cast/crew WHERE media_item_id = ?`
  before inserting new data. Combined with the transaction, re-enrichment
  of `needs_review=true` items is fully idempotent — stale provider results
  are replaced atomically.
- **Bulk enrichment (`enrich_library`):** Finds enrichable items via
  `find_enrichable_by_library_id` (LEFT JOIN SQL pushdown — no in-memory
  materialisation for large libraries), then processes each through
  `enrich_item` with a 120s per-item timeout and `Arc<AtomicBool>`
  cancellation support. Publishes `BulkEnrichmentProgress` domain events
  every N items for observability.
- **Enrichment is distinct from scanning:** Not auto-chained. Callers invoke
  `enrich_item(item_id)` or `enrich_library(library_id, cancel)` explicitly.
- **`ItemMetadataUpdated` event** (defined in MAR-021's events.rs) is now
  published after each successful enrichment — subscribers receive it via the
  shared `EventBus`.
- **Technical probing** runs as a parallel batch (dedicated `ProbeService`, 8 concurrent spawns, 30s per-probe timeout) after metadata processing for **every processed item** (success or failure — decoupled from metadata outcome, 2026-08-01 follow-up); a failed probe does not block the flow and is counted in `EnrichmentReport.items_probed` / `probe_failed`. The probe runner is injectable via the `ProbeRunner` trait (default `FfprobeRunner`). Probe-if-missing: files whose stored probe `updated_at` ≥ `mtime` are not re-probed on re-runs.
- **Linked tables populated:** genres (`media_item_genres`), cast
  (`media_item_cast`), crew (`media_item_crew`), TV shows/seasons
  (`tv_shows`, `tv_seasons`, plus `link_to_season` on `media_items`),
  artists/albums (`artists`, `albums`, plus `link_to_album` on `media_items`).
- **Case-insensitive name matching:** Genre, artist, and person lookups use
  `LOWER(name) = LOWER(?)` via new `find_by_name_case_insensitive` repo
  functions. Names are stored in lowercase for consistency across providers.
- **Batch write helpers (2026-08-01):** `write_genres_in_tx`, `write_cast_in_tx`,
  and `write_crew_in_tx` use batch repository operations (`find_by_names`,
  `insert_batch`, `tag_items_batch`, `credit_as_cast_batch`,
  `credit_as_crew_batch`) to reduce N writes to 4 queries: 1 DELETE clear +
  1 SELECT lookup + 1 INSERT batch (new entities) + 1 INSERT batch (junction
  rows). Empty inputs short-circuit to a no-op.
- **Provider routing fix (2026-08-01):** TV fallback no longer inspects
  `provider_id` strings to decide which provider to call for details; the
  search path (primary vs. fallback) tracks the correct provider reference
  directly.
- **NotFoundProvider (2026-08-01):** Extracted from `crates/mariner/src/main.rs`
  into `crates/core/src/metadata/not_found.rs` as a reusable public type,
  available to both the binary crate and the benchmark harness.
- **Benchmark enrichment (2026-08-01):** `crates/mariner-bench/` gained
  `--enrich` (run enrichment after scanning) and `--live` (use real
  providers instead of StubProvider) flags. Default mode uses StubProvider
  with zero network cost for pipeline-overhead measurement. Grand summary
  includes an `ENRICHMENT TOTAL` block and true wall-clock (scan +
  enrichment) when `--enrich` is used.

**Filename parser (MAR-024, 2026-08-01):** `crates/core/src/filename_parser.rs` —
`parse_filename(path, library_type)` extracts a searchable query from media
file paths. Supported conventions:

- **Movie:** Title + optional year. Handles `(2010)` parenthesized years,
  standalone years, scene-release naming (`Movie.Name.2010.1080p.BluRay.x264-GROUP`),
  `[Group]` tags, quality/encoding tokens (1080p, BluRay, x264, DTS, etc.),
  and dot/underscore separators.
- **TV:** Show name + season/episode. Handles `S01E02`, `s02e05` (case-insensitive),
  `1x02` format, multi-episode files (`S01E02E03`), and season-from-parent-dir
  (`Show Name/Season 2/s02e05.mkv`).
- **Music:** Track number, album/artist hints from directory structure
  (`Artist/Album/01 Track.mp3` or `Artist - Album/01 Title.flac`).
  Disc-track format (`1-01`) extracts the track number correctly.

Returns `None` for unparseable paths (purely numeric stems, no extension).

**Provider data extension (MAR-024, 2026-08-01):** `ProviderMetadata` gained
five new fields: `genres: Vec<ProviderGenre>`, `cast: Vec<ProviderCastMember>`,
`crew: Vec<ProviderCrewMember>`, `seasons: Vec<ProviderSeason>`,
`artist_credits: Vec<ProviderArtistCredit>`. New types in `metadata/provider.rs`.

- **TMDb:** Uses `append_to_response=credits` (one API call) to fetch genres,
  cast, crew, and seasons alongside the existing details.
- **TVDb:** Extended records (`/movies/{id}/extended`, `/series/{id}/extended`)
  provide `genres`, `characters` (cast), and `seasons`. No crew data available
  from TVDb extended records.
- **MusicBrainz:** `inc=artist-credits+ratings+tags` on the release-group detail
  fetch provides artist credits and freeform user tags (stored as genres).

**AppState update (MAR-024, 2026-08-01):** `api::AppState` gained an optional
`enrichment_service: Option<EnrichmentService>` field, set via the
`with_enrichment()` builder method. When present, handlers can extract it via
`FromRef`. `ServiceError` gained `Provider` and `Enrichment` variants;
`ApiError` maps them to their respective HTTP status codes.

**Playback resume state (MAR-025, 2026-08-01):** `crates/core/src/services/playback.rs` — `PlaybackService` (ADR-027, one capability: where a user left off). Thresholds: `COMPLETION_THRESHOLD = 0.95` (position ≥95% of duration flips `completed`) and `IGNORE_FLOOR = 0.05` (position <5% creates no row at all — accidental brief opens don't clutter continue-watching). One row per (user, media_item) pair, upserted per update (never an append log); `updated_at` is caller-supplied to the repo upsert so tests control time. Continue-watching query pushes the floor comparison into SQL (`position_seconds >= floor * duration_seconds`, `completed = 0`, ordered `updated_at DESC`). "Next up" (`PlaybackService::next_up`) is pure episode-sequence resolution via `media_item::find_next_after_episode` (same season → next season fallback; excludes other shows; `None` for movies/music and the show's last episode). **Single-owner default until MAR-033/034:** `ensure_default_owner()` creates a `owner` user (placeholder non-validating Argon2id PHC hash — real hashing lands with MAR-033) at first run in `main.rs`; the schema needs no change when multi-user lands. **API endpoints shipped 2026-08-02** (position update / continue-watching / next-up) — `PUT/GET /items/{id}/playback-state`, `GET /continue-watching`, `GET /items/{id}/next-up`; see the router table below.

**Smart playlists (MAR-026, 2026-08-01):** `migrations/20260801000004_smart_playlists.sql` + `models/smart_playlist/` (ADR-023: model/repo/tests) + `services/smart_playlist.rs` (`SmartPlaylistService`, ADR-027) + **full API surface** (schema + repo + service + endpoints in one task — no deferral). A smart playlist is a saved query, not a snapshot: `rules` (JSON array of `{field, operator, value}` clauses, implicit **AND**, `CHECK (json_valid(rules))` at the schema level) is re-parsed and re-evaluated against the current DB state on every read. `owner_user_id → users ON DELETE RESTRICT` (same rationale as MAR-016 collections — a playlist has identity worth preserving; deliberate contrast to favorites/playback CASCADE). `sort_order` is **result-level** ordering stored as a bare enum string: `added_desc` (default), `added_asc`, `rating_desc`, `rating_asc`, `year_desc`, `year_asc`, `title_asc`. Supported rule fields/operators (the AND-only decision is deliberate v1 scope; OR is expressed as array values on one field):

| Field | Operators | Value | SQL |
|---|---|---|---|
| `genre` | `in` / `not_in` | `Vec<String>` (lowercased at create) | `EXISTS` subquery on `media_item_genres` — never a JOIN, so an item with two matching genres appears once |
| `year` | `eq`/`gt`/`gte`/`lt`/`lte` | `i64` | `mm.year <op> ?` — NULL year never matches |
| `rating` | `eq`/`gt`/`gte`/`lt`/`lte` | `f64` | `mm.vote_average <op> ?` — NULL rating never matches |
| `added_within_days` | — | `i64` days | sliding window `mi.created_at >= now - days*86400` (now caller-supplied to the repo so tests control time) |
| `watched` | — | `bool` | owner-scoped `EXISTS/NOT EXISTS` on `playback_state.completed = 1` (MAR-025); partial progress counts as unwatched |
| `library_type` | `eq` / `not_eq` | string (`movie`/`tv`/`music`/`other`, validated at create) | `l.type <op> ?` |
| `title` | — | string | `mm.title LIKE '%' || ? || '%'` — the MAR-015 reuse, no FTS5 |

Unknown rule fields/operators are rejected **at create-time** (serde internal-tagged enum + `validate_and_normalize` in the service — 422), so invalid rules never reach the DB; read-time parse failure means manual tampering (422, never a panic). Evaluation: `SmartPlaylistService::evaluate` → `models/smart_playlist/repo.rs` `find_matching_items` + `count_matching_items` (one parameterized `QueryBuilder` query, `NULLS FIRST/LAST` ORDER BY) → `enrich_items` (same enrichment as every listing). Empty rules = match-everything; no-match evaluation returns an empty page, not an error. `rules` stored via `sqlx::types::Json<serde_json::Value>` (core gained the `json` feature) so the DTO boundary is infallible. `SmartPlaylistId` newtype added (ADR-024). No config fields — `mariner.toml.example` unchanged.

## Schema design (MAR-003, MAR-005, MAR-006)

**`migrations/20260725000001_initial_schema.sql`:**
- Tables: `libraries`, `media_items`, `media_metadata`, `metadata_overrides`, `users`
- `ON DELETE RESTRICT` everywhere — no silent cascades (ADR-011)
- `UNIQUE(name)` on libraries; `UNIQUE(library_id, path)` on media_items
- Overrides are additive: provider data in `media_metadata`, manual edits in `metadata_overrides`
- Timestamps: Unix epoch seconds, `INTEGER`
- Password hashes: Argon2id, PHC format (hashing logic deferred to MAR-025)
- All inserts use `RETURNING *` — no INSERT + SELECT round-trip

**`migrations/20260726000001_add_missing_since.sql` (MAR-005):**
- `missing_since INTEGER` on `media_items` — NULL = present, timestamp = soft-delete
- Batch operations: `insert_batch`, `update_size_mtime_batch`, `mark_missing_batch`, `clear_missing_batch`

**`migrations/20260726000002_extend_media_metadata.sql` (MAR-006 review):**
- Added `provider_id TEXT`, `release_date TEXT`, `vote_average REAL`, `vote_count INTEGER`
- Genres/cast/crew → deferred

**`migrations/20260730000001_collections.sql` (MAR-016):**
- Tables: `collections` (id, name, owner_user_id → users RESTRICT, created_at, updated_at), `collection_items` (id, collection_id → collections CASCADE, media_item_id → media_items CASCADE, position INTEGER, created_at)
- `collections.owner_user_id` uses `ON DELETE RESTRICT` — consistent with ADR-011's RESTRICT-everywhere default. Deleting a user should not silently orphan or destroy their collections.
- `collection_items.media_item_id` uses `ON DELETE CASCADE` — a deliberate, documented exception to ADR-011. Losing a join-row when a media item is deleted just shrinks a collection by one item; it's not data loss. `collection_items.collection_id` also uses CASCADE — deleting a collection removes membership rows (meaningless without the parent).
- `UNIQUE(collection_id, media_item_id)` prevents duplicate membership.
- `position` is a simple integer for manual ordering; gaps/duplicates handled at application layer.

**`migrations/20260730000002_tv_shows_seasons.sql` (MAR-017):**
- Tables: `tv_shows` (id, library_id → libraries RESTRICT, title, provider_id, provider, created_at, updated_at), `tv_seasons` (id, show_id → tv_shows RESTRICT, season_number, provider_id, created_at, updated_at)
- `media_items` gains `season_id` (→ tv_seasons RESTRICT) and `episode_number` — both NULL for movies/music, populated for TV episodes
- `UNIQUE(show_id, season_number)` on tv_seasons prevents duplicate season numbers within a show
- Partial unique index `idx_media_items_season_episode` on `(season_id, episode_number) WHERE season_id IS NOT NULL` — schema-level guard against two files in the same season claiming the same episode
- `media_items` stays the single source of truth for files — an episode is just a `media_item` with season_id/episode_number populated, reusing all of MAR-004/005's scanning/dedup/change-detection logic

**`migrations/20260730000003_artists_albums.sql` (MAR-018):**
- Tables: `artists` (id, name UNIQUE, provider_id, provider, created_at, updated_at), `albums` (id, artist_id → artists RESTRICT, title, year, provider_id, created_at, updated_at, UNIQUE(artist_id, title))
- `media_items` gains `album_id` (→ albums RESTRICT) and `track_number` — both NULL for movies/TV, populated for music tracks
- **Known simplification:** No disc-number support in v1. Multi-disc albums with colliding track numbers unhandled. No `UNIQUE(album_id, track_number)` constraint — would incorrectly reject multi-disc albums.
- Compilation/various-artists albums unhandled in v1.
- **Index discipline (2026-07-30):** Removed 5 redundant explicit indexes whose column(s) duplicate the leftmost column of a UNIQUE constraint (SQLite's implicit UNIQUE index covers the lookup): `idx_media_items_library_id`, `idx_media_metadata_media_item_id`, `idx_metadata_overrides_media_item_id`, `idx_collection_items_collection_id`, `idx_tv_seasons_show_id`. Added `idx_media_items_missing_since` (on `media_items(missing_since)` in the MAR-005 migration) and `idx_media_items_album_id` (on `media_items(album_id)` in the MAR-018 migration).

**`migrations/20260731000001_genres.sql` (MAR-019):**
- Tables: `genres` (id, name UNIQUE, created_at, updated_at), `media_item_genres` (id, media_item_id → media_items CASCADE, genre_id → genres CASCADE, UNIQUE(media_item_id, genre_id))
- CASCADE on both FKs — deliberate exception to ADR-011's RESTRICT-everywhere default, same pattern as MAR-016's `collection_items`
- Explicit index `idx_media_item_genres_genre_id` on `media_item_genres(genre_id)` — the UNIQUE(media_item_id, genre_id) index does NOT have genre_id as its leftmost column, so a standalone genre_id index is needed for reverse genre→item lookups
- Genres attach at the `media_item_id` level uniformly for both movies and TV. The rejected alternative (genre on `tv_shows.id` for TV + `media_item_id` for movies — a polymorphic join) would branch every genre query on media type. The accepted trade-off is redundancy (show-level genre duplicated across episode rows) for one uniform join path.

**`migrations/20260731000002_cast_crew.sql` (MAR-020):**
- Tables: `people` (id, name, provider_id nullable, headshot_url nullable, created_at, updated_at), `media_item_cast` (id, media_item_id → media_items CASCADE, person_id → people CASCADE, character_name nullable, billing_order, created_at, UNIQUE(media_item_id, person_id, character_name)), `media_item_crew` (id, media_item_id → media_items CASCADE, person_id → people CASCADE, job, created_at, UNIQUE(media_item_id, person_id, job))
- CASCADE on both FK sides in both join tables — same deliberate exception pattern as MAR-016/MAR-019
- No UNIQUE on people(name) — different people can share the same name
- Same person can play multiple characters on the same item (different character_name rows)
- Same person can hold multiple crew roles on the same item (different job rows)
- Explicit indexes `idx_media_item_cast_person_id` and `idx_media_item_crew_person_id` for reverse person→credit lookups
- Cast/crew attach at the `media_item_id` level uniformly, same convention as MAR-019 genres

**`migrations/20260731000003_technical_info.sql` (MAR-021):**
- Tables: `media_technical_info` (1:1 with media_item — `UNIQUE(media_item_id)`, `container`, `video_codec`, `audio_codec`, `resolution_width`, `resolution_height`, `duration_seconds REAL`, `created_at`, `updated_at`), `media_audio_tracks` (`track_index`, `codec`, `language`, `channels`, `UNIQUE(media_item_id, track_index)`), `media_subtitle_tracks` (`track_index`, `codec`, `language`, `UNIQUE(media_item_id, track_index)`)
- CASCADE on all three `media_item_id` FKs — derived data, deliberate exception to ADR-011's RESTRICT-everywhere default, same pattern as MAR-016/019/020 join tables
- Summary columns all nullable (a music file has no video stream; a video may have no audio); `duration_seconds` is REAL (fractional) — whole-second rounding would lose precision for playback/seek math
- Re-probing upserts the summary row (`ON CONFLICT(media_item_id) DO UPDATE`, original `created_at` preserved) and delete-and-reinserts track rows — never duplicates
- No explicit per-table `media_item_id` index — the `UNIQUE(media_item_id, track_index)` indexes already have it as leftmost column (index discipline, 2026-07-30)
- Probing runs as a batched step of MAR-024's enrichment pipeline — never inline during scanning (MAR-021 design decision; ffprobe is now a required host dependency)

**`migrations/20260731000004_user_favorites.sql` (MAR-022):**
- Table: `user_favorites` (id, user_id → users CASCADE, media_item_id → media_items CASCADE, created_at, UNIQUE(user_id, media_item_id))
- **Both FKs CASCADE — deliberately different from `collections.owner_user_id`'s RESTRICT (MAR-016).** A collection has its own identity worth preserving (a name, a curated order) even if its owner is deleted, which is why MAR-016 chose RESTRICT. A favorite is not an independent entity — it's purely a marker with no identity of its own beyond the (user, item) pair — so cascading it away when either side disappears loses nothing worth preserving. Stated explicitly so the difference from collections' FK choice reads as deliberate, not inconsistent.
- Explicit index `idx_user_favorites_media_item_id` on `(media_item_id)` — same reasoning as `idx_collection_items_media_item_id` (MAR-016): the UNIQUE(user_id, media_item_id) implicit index has user_id as its leftmost column, so it doesn't cover media_item_id-only lookups (reverse item→user queries, and the FK check scan when a media_item is deleted).

**`migrations/20260801000001_content_rating.sql` (MAR-023):**
- `media_metadata` gains one nullable column: `content_rating TEXT` (e.g. "PG-13", "TV-MA", "NC-17") — free text, not an enum, since rating systems vary by provider/region
- Values are stored verbatim; cross-provider/region normalization is deliberately unhandled (MAR-034's concern — this task only makes the data storable)
- Content rating is now a **first-class citizen**: `ProviderMetadata.content_rating` (providers populate it), `NewMediaMetadata`/`UpdateMediaMetadata` + builders, `insert`/`update`/`upsert_from_provider` SQL (upsert writes whatever the provider returns, same replace-convention as `vote_average`), `EffectiveMetadata.content_rating` (non-overridable pass-through, like `release_date`), and the API `ItemResponse.content_rating` DTO field. Manual overrides in `metadata_overrides` are untouched — content_rating is deliberately NOT one of `OVERRIDE_FIELDS`
- Provider conventions: **TMDb** — US-first (`iso_3166_1 == "US"`), else first entry; movie certification from `release_dates`, TV rating from `content_ratings` (both lenient — failure yields None, never fails the details fetch). **TVDb** — extended endpoints (`/movies/{id}/extended`, `/series/{id}/extended`) carry `contentRatings`; first non-empty `name` (country-code format unverified, no region preference). **NFO** — Kodi `<mpaa>` element. **MusicBrainz** — no content ratings exist; always `None`

**`migrations/20260801000002_needs_review.sql` (MAR-024):**
- `media_metadata` gains `needs_review INTEGER NOT NULL DEFAULT 0` — set when enrichment auto-selects the best-ranked result from ambiguous provider search results without human disambiguation
- sqlx maps `INTEGER` to Rust `bool` — `false` = unambiguous or human-confirmed, `true` = auto-selected, needs human review

**`migrations/20260801000003_playback_state.sql` (MAR-025):**
- Table: `playback_state` (id, user_id → users CASCADE, media_item_id → media_items CASCADE, `position_seconds REAL`, `duration_seconds REAL`, `completed INTEGER NOT NULL DEFAULT 0`, created_at, updated_at, `UNIQUE(user_id, media_item_id)`)
- **Both FKs CASCADE — deliberately different from `collections.owner_user_id`'s RESTRICT (MAR-016)**, same reasoning as MAR-022's favorites: a playback position has no independent identity worth preserving once the user or the item is gone
- Positions/durations are REAL (fractional) — consistent with `media_technical_info.duration_seconds` (MAR-021); whole-second rounding would corrupt playback/seek math
- `completed` flips via the 95% completion threshold (PlaybackService constant); completed rows drop out of continue-watching
- Explicit index `idx_playback_state_media_item_id` on `(media_item_id)` — same reasoning as `idx_user_favorites_media_item_id` (MAR-022): the UNIQUE(user_id, media_item_id) implicit index doesn't cover media_item_id-only lookups (reverse queries + FK check scan on item delete)
- Upsert preserves original `created_at` on conflict (same convention as `media_technical_info`); `ON CONFLICT(user_id, media_item_id) DO UPDATE`

**`migrations/20260802000001_subtitles.sql` (MAR-030):**
- Table: `subtitles` (id, media_item_id → media_items CASCADE, `language` nullable, `format` TEXT NOT NULL — normalized name (`srt`/`ass`/`vtt`) or the raw codec for unsupported formats like `hdmv_pgs_subtitle`, `source` TEXT NOT NULL CHECK in ('embedded','external'), `forced` INTEGER NOT NULL DEFAULT 0, `is_default` INTEGER NOT NULL DEFAULT 0 — `default` is a SQL keyword, `track_index` nullable (ffprobe stream index for embedded; NULL for sidecars), `file_path` nullable (sidecar path, or extracted standalone file for embedded once extracted), `converted_path` nullable (WebVTT cache file once converted; never set for native-VTT tracks), created_at, updated_at, `UNIQUE(media_item_id, source, track_index)`)
- **CASCADE on the media_item_id FK** — derived data, same deliberate exception pattern as MAR-016/019/020/021; a track row is meaningless without its file
- **Discovery is on-demand** (first `GET /items/{id}/subtitles`), never during scanning/enrichment — rows persist, so discovery runs once per item; embedded dedupe via `INSERT OR IGNORE` + the UNIQUE constraint (external rows carry NULL track_index, which SQLite treats as distinct in UNIQUE indexes, so sidecars are never accidentally deduped)
- `forced`/`is_default` come from the ffprobe disposition for embedded tracks; sidecars default to 0/0
- No explicit media_item_id index — the UNIQUE(media_item_id, source, track_index) index has media_item_id as its leftmost column (index discipline)
- `language` is lowercased ISO 639 (full 639-1 two-letter + curated common three-letter codes); unrecognized suffixes store NULL, never a guess
- Cache files live outside the DB in `subtitles.cache_dir` (default `./data/subtitles`, `[subtitles]` config section) — `{cache_dir}/{item_id}/{track_id}.{ext}` for extraction, `.vtt` for conversion

## Metadata providers (`crates/core/src/metadata/`)

**Provider gateway (MAR-037):** Replaced hardcoded `EnrichmentService::search_and_fetch` with a configurable, per-library-type `Gateway`. Providers split into three sibling traits: `MatchProvider` (search → id → fetch_details), `FieldEnricher` (adds fields to matched items), `ArtworkFetcher` (future image download). The gateway walks match providers in order (fall-through on `NotFound`/empty only, abort on `ProviderFailure`/`RateLimited`/`InvalidCredentials`), then runs all field enrichers (best-effort — failures log and continue).

**Module layout:** `error.rs` (ProviderError), `types.rs` (ProviderMetadata, ProviderId, ProviderKind, enrichment types), `traits.rs` (MatchProvider, FieldEnricher, ArtworkFetcher, RateLimit), `gateway.rs` (Gateway), `pacing.rs` (RateLimiter with background refill), `providers/` directory with tmdb, tvdb, musicbrainz, itunes, wikipedia, stub, not_found.

**Config:** `[providers]` section in mariner.toml — per-library-type ordered lists of match_providers, field_enrichers, artwork_fetchers. Per-provider keys via `MARINER_PROVIDERS__<NAME>__KEY` env vars. Built-in defaults: Movie=[TMDb→Wikipedia], TV=[TVDb→TMDb→Wikipedia], Music=[MusicBrainz→iTunes→Wikipedia].

**Keyless providers added (MAR-037):** iTunes Search API (~20 calls/min, music match fallback), Wikipedia/Wikidata (1 req/s, multilingual overview fallback + genre enrichment).

**Pacing:** Per-provider `RateLimiter` (token bucket with background refill) gated by `Gateway::pace()` before each provider call. TMDb ~40/s, MusicBrainz 1/s, iTunes 20/min, Wikipedia 1/s.

**Provider research (updated 2026-08-03):** `docs/metadata-provider.md` has the verified survey of the full provider universe with corrected rate limits (iTunes: ~20/min NOT unlimited, AniList: 90/min confirmed with current 30/min degradation, Trakt/Discogs/Open Library/IGDB limits confirmed). Recommendation matrix updated with MAR-037 as shipped, MAR-038 (Trakt/Discogs/AniList) deferred.

**MAR-024 enrichment types:** `ProviderMetadata` gained `genres` (`Vec<ProviderGenre>`), `cast` (`Vec<ProviderCastMember>`), `crew` (`Vec<ProviderCrewMember>`), `seasons` (`Vec<ProviderSeason>`), and `artist_credits` (`Vec<ProviderArtistCredit>`). All providers populate these (empty vecs where the source doesn't have the data).

**StubProvider** — in-memory canned data for testing. Implements `Default`. Also exposes `with_custom_data(Vec<ProviderMetadata>)` for test injection. Includes `stub-movie-full` and `stub-tv-full` records with full enrichment data. (7 tests)

**TmdbProvider** (MAR-007/MAR-024) — Bearer token auth via provider key in `[providers]` config. Uses `append_to_response=credits` on detail fetches (single API call for genres, cast, crew, and seasons alongside existing fields). (19 tests, wiremock)

**TvdbProvider** (MAR-008/MAR-024) — Lazy login, JWT token. Extended endpoints (`/movies/{id}/extended`, `/series/{id}/extended`) now also capture `genres`, `characters` (cast), and `seasons` (TV only). No crew data available from TVDb. (19 tests, wiremock)

**MusicBrainzProvider** (MAR-009/MAR-024) — No API key, 1 req/s rate limit. Detail fetch now includes `inc=artist-credits+ratings+tags` — tags stored as genres, artist credits mapped to `ProviderArtistCredit`. (13 tests, wiremock)

**Shared HTTP client** (`http_client.rs`): `reqwest::Client` with 30s timeout, rustls TLS, `Mariner/0.1.0` UA. All providers reuse this factory.

**Provider research (2026-08-01):** `docs/metadata-provider.md` is the canonical, verified record of the external provider universe — every provider surveyed (movie/TV companions, music, anime, books/comics/games/subtitles, artwork), with free-tier status, key requirements, verified rate limits, doc URLs, and a recommendation matrix for future provider tasks. The NOT VERIFIED list (Fanart.tv, OpenSubtitles, AniDB, MAL, Douban, OMDb quota, Deezer/Genius/Last.fm/Google Books/Kitsu limits) marks everything that needs human confirmation before integration.

**NFO import/export** (`nfo.rs` — MAR-010) — Standalone module, NOT a `MetadataProvider` impl (trait shape doesn't fit sidecar files). Movie NFO only (`<movie>` root). TV episodes deferred. Uses `quick-xml`. Export is standalone — never wired to scanner automatically (ADR-011). Content rating maps to the Kodi `<mpaa>` element. (11 tests)

## Domain models — repository pattern (`crates/core/src/models/`)

Per **ADR-014**: each module owns its struct definition + all typed async functions for that table. No raw SQL outside these files.

**MAR-024 executor parameter change:** Several repo functions now accept `impl sqlx::Executor<'_, Database = sqlx::Sqlite>` instead of `&SqlitePool` for transaction support in the enrichment pipeline. `SqlitePool` implements `Executor`, so existing callers passing `&pool` remain compatible. **Exceptions** (`link_to_season`, `link_to_album`, `album::insert`) remain at `&SqlitePool` because they make multiple DB calls (validate + mutate + read-back) and `impl Executor` is not `Copy` — passing a `&mut Transaction` would be consumed on first use. These need restructuring (e.g., UPDATE...RETURNING) before they can accept a generic executor.

Functions changed to `impl Executor`:
- `media_metadata::upsert_from_provider`
- `genre::insert`, `genre::find_by_name_case_insensitive`, `genre::tag_item`
- `person::insert`, `person::find_by_name_case_insensitive`, `person::credit_as_cast`, `person::credit_as_crew`
- `tv_show::insert`, `tv_show::find_by_title_and_library`
- `tv_season::insert`, `tv_season::find_by_show_id_and_season_number`
- `artist::insert`, `artist::find_by_name_case_insensitive`
- `album::find_by_artist_id_and_title`

| Module | Key structs | Key functions |
|--------|------------|---------------|
| `library.rs` | `Library`, `LibraryType` (Movie/Tv/Music/Other) | `insert`, `find_by_id`, `find_by_name`, `count`, `delete` |
| `media_item.rs` | `MediaItem` (missing_since: Option<i64>, season_id: Option<i64>, episode_number: Option<i64>, album_id: Option<i64>, track_number: Option<i64>), `MediaItemWithLibrary`, `ScanPreload`, `FindByGenrePaginated`, `FindByPersonPaginated`, `NextEpisodeParams` (MAR-025) | `insert`, `find_by_id`, `find_with_library_by_id`, `find_by_library_id_paginated`, `count_by_library_id`, `counts_by_library_ids`, `update_size_mtime`, `mark_missing`, `clear_missing`, `link_to_season`, `link_to_album`, `find_by_season_id`, `find_by_show_id`, **`find_next_after_episode`** (MAR-025 — next episode in show after a (season, episode) point, same season → next season fallback), `find_by_genre_id_paginated`, `find_by_person_id_paginated`, batch variants, **`search_by_title`**, **`count_search_by_title`** |
| `media_metadata.rs` | `MediaMetadata` (needs_review: bool — MAR-024), `NewMediaMetadata`, `UpdateMediaMetadata`, `UpsertMetadata` | `insert`, `find_by_media_item_id`, `find_optional_by_media_item_id`, `find_by_media_item_ids`, `upsert_from_provider`, `delete`, **`push_content_rating_filter`** (MAR-034 — the shared SQL predicate builder for parental controls, ADR-014) |
| `metadata_override.rs` | `MetadataOverride`, `EffectiveMetadata` (title + 4 overridable fields + all non-overridable + has_overrides flag) | `apply_override`, `clear_override`, `effective_metadata`, `effective_metadata_batch` |
| `user.rs` | `User` (password_hash: PHC/Argon2id; max_content_rating/pin_hash/pin_failed_attempts/pin_locked_until — MAR-034), `UpdateUser` (gains max_content_rating/pin_hash) | `insert`, `find_by_id`, `find_by_username`, `update`, `delete`, `record_pin_failure`, `set_pin_locked`, `clear_pin_failures` (MAR-034 lockout) |
| `collection.rs` | `Collection`, `NewCollection`, `CollectionItem`, `NewCollectionItem` | `insert`, `find_by_id`, `find_by_owner_id`, `update_name`, `delete`, `count_by_owner_id`, `add_item`, `remove_item`, `update_item_position`, `find_items_by_collection_id`, `count_items_by_collection_id`, `reorder_items` |
| `favorite.rs` | `UserFavorite` | `add` (idempotent — a duplicate (user, item) pair returns the existing row via INSERT OR IGNORE, no error), `remove` (idempotent), `list_for_user` (newest first), `is_favorited` |
| `playback_state.rs` | `PlaybackState`, `UpsertPlaybackState` | `upsert` (one row per (user, item) pair — ON CONFLICT upsert, `updated_at` caller-supplied, original `created_at` preserved), `find_by_user_and_item`, `find_continue_watching` (completed=0 + SQL-pushed ignore-floor, `updated_at DESC`) |
| `smart_playlist.rs` | `SmartPlaylist` (rules: `Json<serde_json::Value>`), `NewSmartPlaylist`, `SmartPlaylistRule` (serde `tag = "field"` — genre/year/rating/added_within_days/watched/library_type/title), `GenreOperator`, `ComparisonOperator`, `EqualityOperator`, `SmartPlaylistSort` (7 orders) | `insert`, `find_by_id`, `find_by_owner_id`, `update` (full replace), `delete`, **`find_matching_items` + `count_matching_items`** (dynamic `QueryBuilder` SQL: AND-combined rules, EXISTS for genre/watched, sliding added window, `NULLS FIRST/LAST` sort; both take `Option<&ContentRestriction>` — MAR-034) |
| `tv_show.rs` | `TvShow`, `NewTvShow` | `insert`, `find_by_id`, `find_by_library_id`, `find_by_title_and_library` (MAR-024), `delete` |
| `tv_season.rs` | `TvSeason`, `NewTvSeason` | `insert`, `find_by_id`, `find_by_show_id`, `find_by_show_id_and_season_number` (MAR-024), `delete` |
| `artist.rs` | `Artist`, `NewArtist` | `insert`, `find_by_id`, `find_by_name`, `find_by_name_case_insensitive` (MAR-024), `delete` |
| `album.rs` | `Album`, `NewAlbum` | `insert`, `find_by_id`, `find_by_artist_id`, `find_by_artist_id_and_title` (MAR-024), `delete` |
| `genre.rs` | `Genre`, `NewGenre`, `MediaItemGenre` | `insert`, `find_by_id`, `find_by_name`, `find_by_name_case_insensitive` (MAR-024), `delete`, `tag_item`, `untag_item`, `find_genres_for_item`, `find_item_ids_by_genre`, `count_items_by_genre` |
| `person.rs` | `Person`, `NewPerson`, `MediaItemCast`, `NewMediaItemCast`, `MediaItemCrew`, `NewMediaItemCrew`, `CastWithPerson`, `CrewWithPerson` | `insert`, `find_by_id`, `find_all`, `find_by_name`, `find_by_name_case_insensitive` (MAR-024), `find_by_names`, `insert_batch`, `delete`, `credit_as_cast`, `credit_as_cast_batch`, `uncredit_cast`, `credit_as_crew`, `credit_as_crew_batch`, `uncredit_crew`, `find_cast_for_item`, `find_crew_for_item`, `find_cast_for_items_batch`, `find_crew_for_items_batch`, `count_credits_by_person`, `count_credits_by_people_batch`, `count_items_by_person` |
| `technical_info.rs` | `MediaTechnicalInfo`, `MediaAudioTrack`, `MediaSubtitleTrack` | `store_probe_result`, `find_optional_by_media_item_id`, `find_audio_tracks_by_media_item_id`, `find_subtitle_tracks_by_media_item_id` |
| `subtitle.rs` | `Subtitle` (language/format/source/forced/is_default/track_index/file_path/converted_path), `SubtitleSource` (Embedded/External — sqlx Type/Decode, stored TEXT), `NewSubtitle` | `insert_or_ignore` (executor-aware; INSERT OR IGNORE dedupes embedded via UNIQUE(media_item_id, source, track_index)), `find_by_media_item_id`, `find_by_id_and_item` (serves only own item's tracks), `mark_extracted`, `mark_converted` |
| `session.rs` | `Session` (token/user_id/created_at/expires_at + `pin_override_expires_at: Option<i64>` — MAR-034), `NewSession` | `insert`, `find_by_token`, **`activate_pin_override`** (MAR-034 — sets `pin_override_expires_at = expires_at`, returns the expiry), `delete`, `delete_expired`, `delete_by_user` |

**Override layering rule:** effective = override_value OR provider_value OR NULL, field by field. Provider data is never mutated — verified by `metadata_override_does_not_destroy_provider_values` integration test.

**Validation** (at `apply_override` time): `year`/`runtime` must parse as i64, all values must be non-empty, field_name must be in `OVERRIDE_FIELDS`. Returns `InvalidFieldName` or `InvalidFieldValue` before any DB write.

**Search (MAR-015):** `search_by_title` + `count_search_by_title` — `LIKE '%query%'` substring matching on `media_metadata.title`, optional `libraries.type` filter. Joins through media_metadata + libraries. Paginated. FTS5 explicitly deferred.

## Scanner engine (`crates/core/src/scanner.rs`)

Two-phase: (1) async filesystem walk (tokio::fs, Vec-based iterative DFS, symlink-loop detection), collecting `ScannedFile` structs; (2) batch DB operations — compare against preloaded `HashMap<String, ScanPreload>`, dispatch to `insert_batch` / `update_size_mtime_batch` / `mark_missing_batch` / `clear_missing_batch`. All batch ops in single transactions.

**Hardcoded extension lists per library type:**
- Movie: avi, mkv, mp4, m4v, mov, wmv, flv, webm, mpg, ts, m2ts, iso
- Tv: same as Movie
- Music: mp3, flac, ogg, wma, m4a, aac, wav, opus, aiff, dsf, dff
- Other: all extensions

**ScanReport fields:** files_found, files_inserted, files_skipped, files_updated, files_marked_missing, files_reappeared, issues: Vec\<ScanIssue\>.

**Performance:** 6 193 files in 48ms cold, 44ms incremental. Benchmark binary in `mariner-bench`.

## Configuration system (`crates/core/src/config.rs`)

Three-layer precedence: (1) hardcoded defaults → (2) optional `mariner.toml` → (3) `MARINER_*` env vars (double-underscore nested keys, semicolon list separator).

**Config fields:** server bind/port (default 127.0.0.1:7797), **TLS cert/key paths + trusted_proxies + public_url (MAR-035)**, libraries (Vec\<PathBuf\>), database path (default ./data/mariner.db), log_level (Info), logging (format/file — 2026-08-02), **subtitles.cache_dir (default ./data/subtitles — MAR-030)**, **providers (per-library-type gateway config — MAR-037)**.

**Error:** `ConfigError` (thiserror): FileNotFound, ParseError, InvalidEnvVar, **InvalidConfig (MAR-035 — catches TLS cert without key and vice versa)**.

**Anti-drift checklist:** (1) TOML placement in `mariner.toml.example` — top-level before `[section]`, section fields inside; (2) env var name in `MARINER_ENV_VARS` constant; (3) `test_example_toml_structure` covers new field.

## API layer (`crates/api/`)

### Router table

| Prefix | Route | Method | Handler | OpenAPI tag |
|---|---|---|---|---|
| `/api/v1` | `/health` | GET | `routes::health::health_check` | `system` |
| `/api/v1` | `/openapi.json` | GET | `routes::openapi::serve_spec` | — |
| `/api/v1` | `/docs` | GET | utoipa-scalar | — |
| `/api/v1` | `/auth/login` | POST | `routes::auth::login` | `auth` |
| `/api/v1` | `/auth/logout` | POST | `routes::auth::logout` | `auth` |
| `/api/v1` | `/auth/register` | POST | `routes::auth::register` | `auth` |
| `/api/v1` | `/auth/me` | GET | `routes::auth::me` | `auth` |
| `/api/v1` | `/auth/pin-override` | POST | `routes::auth::pin_override` | `auth` |
| `/api/v1` | `/auth/oidc/login` | GET | `routes::auth::oidc_login` | `auth` |
| `/api/v1` | `/auth/oidc/callback` | GET | `routes::auth::oidc_callback` | `auth` |
| `/api/v1` | `/users` | GET / POST | `routes::users::list/create_user` | `users` |
| `/api/v1` | `/users/{id}` | GET / PUT / DELETE | `routes::users::get/update/delete_user` | `users` |
| `/api/v1` | `/users/{id}/libraries` | GET / PUT | `routes::users::get/set_user_libraries` | `users` |
| `/api/v1` | `/libraries` | GET | `routes::libraries::list_libraries` | `libraries` |
| `/api/v1` | `/libraries/{id}` | GET | `routes::libraries::get_library` | `libraries` |
| `/api/v1` | `/libraries/{id}/items` | GET | `routes::libraries::get_library_items` | `libraries` |
| `/api/v1` | `/genres` | GET | `routes::genres::list_genres` | `genres` |
| `/api/v1` | `/genres/{id}` | GET | `routes::genres::get_genre` | `genres` |
| `/api/v1` | `/genres/{id}/items` | GET | `routes::genres::get_genre_items` | `genres` |
| `/api/v1` | `/people` | GET | `routes::people::list_people` | `people` |
| `/api/v1` | `/people/{id}` | GET | `routes::people::get_person` | `people` |
| `/api/v1` | `/people/{id}/credits` | GET | `routes::people::get_person_credits` | `people` |
| `/api/v1` | `/items/{id}` | GET | `routes::items::get_item` | `items` |
| `/api/v1` | `/search` | GET | `routes::search::global_search` | `search` |
| `/api/v1` | `/smart-playlists` | POST | `routes::smart_playlists::create_playlist` | `smart-playlists` |
| `/api/v1` | `/smart-playlists` | GET | `routes::smart_playlists::list_playlists` | `smart-playlists` |
| `/api/v1` | `/smart-playlists/{id}` | GET | `routes::smart_playlists::get_playlist` | `smart-playlists` |
| `/api/v1` | `/smart-playlists/{id}` | PUT | `routes::smart_playlists::update_playlist` | `smart-playlists` |
| `/api/v1` | `/smart-playlists/{id}` | DELETE | `routes::smart_playlists::delete_playlist` | `smart-playlists` |
| `/api/v1` | `/smart-playlists/{id}/items` | GET | `routes::smart_playlists::get_playlist_items` | `smart-playlists` |
| `/api/v1` | `/collections` | GET / POST | `routes::collections::list/create_collection` | `collections` |
| `/api/v1` | `/collections/{id}` | GET / PUT / DELETE | `routes::collections::get/update/delete_collection` | `collections` |
| `/api/v1` | `/collections/{id}/items` | GET / POST | `routes::collections::get/add_collection_items` | `collections` |
| `/api/v1` | `/collections/{id}/items/order` | PUT | `routes::collections::reorder_collection_items` | `collections` |
| `/api/v1` | `/collections/{id}/items/{itemId}` | DELETE | `routes::collections::remove_collection_item` | `collections` |
| `/api/v1` | `/favorites` | GET | `routes::favorites::list_favorites` | `favorites` |
| `/api/v1` | `/favorites/{itemId}` | PUT / DELETE | `routes::favorites::add/remove_favorite` | `favorites` |
| `/api/v1` | `/items/{id}/metadata` | GET / PUT / DELETE | `routes::overrides::get/apply/clear_override` | `metadata` |
| `/api/v1` | `/items/{id}/technical-info` | GET | `routes::technical_info::get_technical_info` | `items` |
| `/api/v1` | `/shows` | GET | `routes::shows::list_shows` | `shows` |
| `/api/v1` | `/shows/{id}` | GET | `routes::shows::get_show` | `shows` |
| `/api/v1` | `/shows/{id}/seasons` | GET | `routes::shows::get_show_seasons` | `shows` |
| `/api/v1` | `/shows/{id}/items` | GET | `routes::shows::get_show_items` | `shows` |
| `/api/v1` | `/seasons/{id}` | GET | `routes::shows::get_season` | `shows` |
| `/api/v1` | `/seasons/{id}/items` | GET | `routes::shows::get_season_items` | `shows` |
| `/api/v1` | `/artists` | GET | `routes::music::list_artists` | `music` |
| `/api/v1` | `/artists/{id}` | GET | `routes::music::get_artist` | `music` |
| `/api/v1` | `/artists/{id}/albums` | GET | `routes::music::get_artist_albums` | `music` |
| `/api/v1` | `/artists/{id}/items` | GET | `routes::music::get_artist_items` | `music` |
| `/api/v1` | `/albums/{id}` | GET | `routes::music::get_album` | `music` |
| `/api/v1` | `/albums/{id}/items` | GET | `routes::music::get_album_items` | `music` |
| `/api/v1` | `/items/{id}/playback-state` | GET / PUT | `routes::playback::get/update_playback_state` | `playback` |
| `/api/v1` | `/continue-watching` | GET | `routes::playback::get_continue_watching` | `playback` |
| `/api/v1` | `/items/{id}/next-up` | GET | `routes::playback::get_next_up` | `playback` |
| `/api/v1` | `/items/{id}/enrich` | POST | `routes::enrichment::enrich_item` | `enrichment` |
| `/api/v1` | `/items/{id}/stream` | GET / HEAD | `routes::stream::stream_item` | `streaming` (optional `?container=&video_codec=&audio_codec=` for MAR-028 decision layer) |
| `/api/v1` | `/items/{id}/subtitles` | GET | `routes::subtitles::list_subtitles` | `subtitles` (MAR-030 — first request triggers discovery) |
| `/api/v1` | `/items/{id}/subtitles/{track_id}` | GET | `routes::subtitles::serve_subtitle` | `subtitles` (serves WebVTT; on-demand extract + convert, cached) |
| `/api/v1` | `/items/{id}/hls` | GET | `routes::hls::start_hls_session` | `streaming` (MAR-031 — initiates HLS adaptive-bitrate session) |
| `/api/v1` | `/hls/{session_id}/*path` | GET / HEAD | `routes::hls::serve_hls_file` | `streaming` (serves `.m3u8` playlists and `.ts` segments) |

**Routing convention (2026-08-02):** every resource module exposes its own
`pub fn router()` registering full `/api/v1/...` paths; `routes/mod.rs`
composes via `Router::merge`; `create_router` merges (no double prefix). See
`docs/api-endpoint-roadmap.md` §6.

**Middleware:** **ForwardedHeadersLayer (MAR-035 — resolves X-Forwarded-* from trusted proxies, innermost)** → CORS (permissive) → TraceLayer → routes.

**Middleware stack order (innermost first):** ForwardedHeadersLayer → SetRequestId → TraceLayer → PropagateRequestId → CorsLayer. The forwarded layer is innermost so trace logging sees the resolved client IP, not the proxy's.

**Shared state:** `AppState` holds one service per capability (Browse,
Library, Genre, Person, Search, SmartPlaylist, Collection, Favorite,
Override, Show, Music, Playback, Stream, Transcode, **Subtitle** (MAR-030),
**HLS** (MAR-031), optional Enrichment) + the `EventBus` **+ `public_url: Option<String>` (MAR-035)**.
`FromRef` is implemented for every service and for `Option<EnrichmentService>`
(`None` until `with_enrichment`). `AppState::with_subtitles` replaces the
default-constructed subtitle service (main.rs uses it to inject
`config.subtitles.cache_dir`). **`AppState::with_public_url` sets the
externally-visible base URL (MAR-035).**

**DTOs** (in `routes/dto.rs`, per ADR-017/019): `HealthResponse`, `LibraryResponse::from_library()`, `GenreResponse::from_genre()`, `GenreSummary` (`{id, name}` — lightweight genre reference for item embedding), `CastSummary` (`{id, person_id, name, character_name, headshot_url, billing_order}`), `CrewSummary` (`{id, person_id, name, job, headshot_url}`), `PersonResponse::from_person()`, `ItemResponse::from_item()` + `with_genres()` + `with_cast()` + `with_crew()` + `with_favorited()` (MAR-022 — `favorited` batch-stamped on every listing), `PaginatedItemsResponse::from_items()`, `CollectionResponse`, `ShowResponse`/`SeasonResponse`/`ShowDetailResponse`/`SeasonDetailResponse` (+ `ShowSummary`), `ArtistResponse`/`AlbumResponse`/`ArtistDetailResponse`/`AlbumDetailResponse` (+ `ArtistSummary`), `TechnicalSummaryResponse`/`TechnicalInfoResponse`/`AudioTrackResponse`/`SubtitleTrackResponse`, `PlaybackStateResponse`, `OverrideResponse`/`ProviderMetadataResponse`/`MetadataDetailResponse`, **`SubtitleResponse`** (MAR-030 — id/media_item_id/language/format/source/forced/is_default/track_index/timestamps; server-side cache paths deliberately not exposed), `UserResponse` (MAR-033 — id/username/display_name/is_admin/max_content_rating/timestamps; password hashes never exposed), `ShareTokenResponse`, `GuestShareResponse`.

**Request DTOs** (in route modules, not in `dto.rs`): `LoginRequest`/`RegisterRequest`/`PinOverrideRequest` (auth.rs), `CreateUserRequest`/`UpdateUserRequest`/`SetLibrariesRequest` (users.rs), `SmartPlaylistRequest` (smart_playlists.rs), `CollectionRequest`/`AddCollectionItemRequest`/`ReorderEntry`/`ReorderRequest` (collections.rs), `ApplyOverrideRequest`/`ClearOverrideRequest` (overrides.rs), `PlaybackUpdateRequest` (playback.rs), `CreateShareTokenRequest` (share.rs), `AuthResponse` (auth.rs — user + token), `HlsSessionResponse` (hls.rs — session_id/master_playlist_url/active_tiers).

**Genre embedding in items:** `ItemResponse.genres` is populated via `find_genres_for_items_batch` (one JOIN query per request, no N+1), then mapped to `GenreSummary` during the item loop. The same pattern applies to all item-returning endpoints (libraries, search, genre browse, item detail).

**Cast & crew embedding in items (MAR-020):** `ItemResponse.cast` and `ItemResponse.crew` follow the same batch-fetch pattern as genres — `find_cast_for_items_batch` and `find_crew_for_items_batch` each run a single JOIN query per request. All item-returning endpoints (libraries, search, genre browse, person credits, item detail) include cast and crew when available.

**Pagination:** default limit=20, max=100, min=1, default offset=0. Applied consistently via `clamp_pagination`.

**Search endpoint (MAR-015):** `GET /search?q=&type=&offset=&limit=`. LIKE substring matching. Empty query → 200 with empty list. FTS5 deferred.

### Error-to-HTTP mapping

Every handler returns `Result<Json<T>, ApiError>`. `ApiError` has `From` impls for `ModelError`, `ProviderError`, `ScanError`, `ConfigError` — the `?` operator auto-converts to correct status code + JSON `{"code", "message"}`. 4xx exposes detail; 5xx logs detail, returns generic message. Compile-time exhaustiveness guard on the match.

| Internal error | HTTP status | `code` |
|---|---|---|
| `*NotFound` | 404 | `not_found` |
| `InvalidLibraryType`, `InvalidFieldName`, `InvalidFieldValue` | 422 | `unprocessable_entity` |
| `InvalidCredentials` | 401 | `unauthorized` |
| `InvalidPin` (MAR-034 — wrong PIN on `/auth/pin-override`) | 401 | `unauthorized` |
| `PinLocked` (MAR-034 — too many wrong PIN attempts) | 429 | `too_many_requests` |
| `InsufficientPermissions` (MAR-033 — user lacks required role) | 403 | `forbidden` |
| `RegistrationClosed` (MAR-032 — first-run-only registration) | 403 | `forbidden` |
| `ShareTokenNotFound` / `ShareTokenExpired` / `ShareTokenRevoked` (MAR-036) | 401 | `unauthorized` |
| `ShareTokenScopeMismatch` (MAR-036 — token used outside its scope) | 403 | `forbidden` |
| `AmbiguousMatch` | 409 | `conflict` |
| `ProviderFailure` | 502 | `bad_gateway` |
| `RateLimited` | 429 | `too_many_requests` |
| `BadRequest` (e.g. path traversal, missing parameter) | 400 | `bad_request` |
| `DatabaseError`, `FsError`, `Internal` | 500 | `internal_server_error` |
| `ServiceUnavailable` (2026-08-02 — e.g. enrichment with no providers configured) | 503 | `service_unavailable` |
| `SubtitleNotFound` (MAR-030) | 404 | `not_found` |
| `InvalidSubtitleSource` (MAR-030) | 422 | `unprocessable_entity` |
| `SubtitleServiceError::UnsupportedFormat` (MAR-030 — e.g. bitmap subs) | 422 | `unprocessable_entity` |
| `HlsServiceError::NoActiveTiers` (MAR-031 — source too low-res) | 422 | `unprocessable_entity` |
| `HlsServiceError::ItemNotFound` (MAR-034 — restricted item) | 404 | `not_found` |
| `HlsServiceError` (other — HLS/DB/internal) | 500 | `internal_server_error` |

### Dependencies

**api:** axum, tower, tower-http (cors, trace), utoipa + utoipa-scalar, serde/serde_json, sqlx, thiserror, anyhow. **mariner:** tracing, tracing-subscriber (env-filter), tokio (net, time), **axum, axum-server (tls-rustls — MAR-035)**.

## Database lifecycle (`crates/mariner/src/db.rs`)

- `init_pool(path)` — creates parent dirs, opens SQLite, runs migrations, returns pool
- `DbError`: PoolError, MigrationError
- sqlx: `[workspace.dependencies]` at root (`runtime-tokio`, `sqlite`, `derive`). `migrate` + `macros` features only in mariner bin and core dev-deps — never in production core.

## Cross-crate test support

`crates/core/src/test_support.rs` gated behind `test-utils` feature (ADR-018): `test_pool()` (in-memory SQLite + migrations), `now_secs()`. Used by all model test modules + API integration tests via dev-dependency `mariner-core = { features = ["test-utils"] }`.

## Known environment facts

- Rust stable channel, pinned via `rust-toolchain.toml`
- All gates pass: `cargo build/check/fmt/clippy/test --workspace`
- Web framework: Axum (ADR-002); DB: SQLite/sqlx (ADR-003)
- Errors: `thiserror` in core, `anyhow` at api/mariner boundary (ADR-006)
**Host dependencies: `ffprobe` (MAR-021) and `ffmpeg` (MAR-028/029/030) — both resolved from `PATH`**; the subtitle cache dir is configurable (`subtitles.cache_dir`, default `./data/subtitles` — MAR-030). In Docker (MAR-039) both binaries are bundled in the image from Debian's `ffmpeg` package.
- **Docker volume conventions (MAR-039):** media libraries mounted `:ro`; `/app/data` covers the SQLite DB (`./data/mariner.db`), subtitle cache (`./data/subtitles`), and HLS cache (`./data/hls`) — one mount for all three writable defaults. Container runs as uid 1000 — bind mounts need `chown 1000:1000`, named volumes don't.
- **Docker GPU passthrough (MAR-039):** hardware transcoding (NVENC, MAR-029) needs the host NVIDIA Container Toolkit + `video` capability; software transcoding always works. Compose example uses `trusted_proxies = 172.17.0.1` (Docker bridge gateway, per remote-access doc).
- Licensing: dual MIT/Apache-2.0 (ADR-007)
- Providers: pluggable trait (ADR-005)
- Model provider: DeepSeek (ADR-010)

## Known issues / gotchas

- **Crate name `core` collides with Rust std** — package renamed to `mariner-core`. Avoid `std`, `core`, `alloc`, `proc_macro`, `test` as crate names.
- **Parallel test env-var pollution** — `std::env::set_var` is unsafe in multi-threaded contexts. Tests that set MARINER_ vars serialise through a global `Mutex` (`ENV_LOCK`).
- **Migration path resolution** — `sqlx::migrate::Migrator::new()` resolves relative to `CARGO_MANIFEST_DIR`. The mariner crate is at `crates/mariner/`, so paths traverse `../../migrations/`. Must be replicated if another crate runs migrations directly.
- **sqlx::FromRow + custom enums** — custom enums stored as TEXT (like `LibraryType`) need manual `sqlx::Type` + `sqlx::Decode` impls. See `library.rs` for the pattern.
- **No auto-scan on startup** — fresh instance has empty DB until populated externally (bench binary or future trigger-scan endpoint).
- **i32 → i64 widening:** External APIs return i32 for year/runtime/vote_count. All domain types use i64 for SQLite INTEGER consistency. Widening casts live in each provider implementation.
- **`ScanError` and `ConfigError` derive Clone + PartialEq + Eq** (review 2026-07-30), matching `ModelError`/`ProviderError` convention.
