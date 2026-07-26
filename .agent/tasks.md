# Task Queue

## Active

### MAR-006: Metadata provider interface (pluggable agents) — pending

**Context**

Per ADR-005, every metadata source (TMDb, TVDb, MusicBrainz — MAR-007
through MAR-009) implements one common trait, so adding a provider later
never requires touching scan/library logic. This task defines that trait
and proves it out with a stub implementation — no real HTTP calls to any
external provider happen in this task.

**Description**

1. Define a `MetadataProvider` trait in `mariner-core` (e.g.
   `src/metadata/provider.rs`) with, at minimum: a search operation
   (given a title/query and a library type, return candidate matches) and
   a fetch-details operation (given a provider-specific ID, return full
   metadata: title, year, overview, poster reference, runtime). Use
   `async_trait` or native async-in-traits (check what your Rust/edition
   setup actually supports before assuming — don't guess).
2. Define the shared result types (`ProviderSearchResult`,
   `ProviderMetadata` or similar) that every provider implementation will
   return, independent of which provider produced them.
3. Implement one stub/test provider (e.g. `TestProvider` or
   `StubProvider`) that returns fixed, in-memory canned data — no
   network calls. This is what lets this task be fully tested without
   depending on MAR-007/008/009 or any external service being available.
4. `ProviderError` via `thiserror`, covering at minimum: not-found,
   ambiguous-match (multiple equally-plausible results), and a generic
   provider-failure variant for whatever a real HTTP-backed provider will
   need later.

**Design decisions**

- Keep the trait's own doc comments describing *what* it does, not
  which specific external services will implement it — per ADR-012, save
  the "this will back onto TMDb/TVDb/MusicBrainz" context for `.md` docs,
  not the trait's in-code comments.
- No provider-specific configuration (API keys, base URLs) in this task
  — that's additive config each of MAR-007/008/009 brings for itself
  when it exists.

**Out of scope for MAR-006**

- Any real network call to TMDb, TVDb, or MusicBrainz — MAR-007/008/009
- Rate limiting, retries, or caching — caching is MAR-011; rate
  limiting/retries belong to whichever concrete provider needs them
- Wiring the provider trait into the scanner or any API endpoint — no
  caller exists yet

**Acceptance criteria**

- [ ] `cargo build --workspace`, `clippy -D warnings`, and
      `fmt -- --check` all pass
- [ ] Named tests (ADR-013) covering:
  - [ ] The stub provider's `search` returns expected canned results for
        a known query
  - [ ] The stub provider's fetch-details returns expected canned
        metadata for a known ID
  - [ ] A not-found case returns `ProviderError`, not a panic or an
        empty-but-successful result
  - [ ] The trait is usable as a trait object (`Box<dyn MetadataProvider>`
        or equivalent) — write a test that exercises it through the
        trait object, not just the concrete stub type directly, since
        that's how real callers will use it later
- [ ] `.agent/context.md` updated describing the trait shape, the shared
      result/error types, and that only a stub implementation exists so
      far
- [ ] Nothing under "Out of scope" implemented
- [ ] No external service named in in-code doc comments (ADR-012) —
      confirm by reading the diff

**Key constraints from existing ADRs**

- ADR-005: pluggable provider trait, additive — this task **is** that
  trait
- ADR-006: `thiserror` for `ProviderError`
- ADR-012: keep trait doc comments implementation-agnostic
- ADR-013: test list above is mandatory absent explicit permission to
  drop one

**Dependencies**

- None from the schema/scanner tasks — this can technically be built in
  parallel with MAR-004/005, though it'll integrate with `media_metadata`
  (MAR-003) once MAR-011 (metadata cache layer) wires it in


## Backlog

### MAR-007: TMDb integration — pending

**Context**

Implements MAR-006's `MetadataProvider` trait against TMDb — the first
of the three real providers, and the one that establishes the shared
HTTP-client and mock-testing patterns MAR-008/009 will reuse.

**Description**

1. Implement `TmdbProvider` implementing the `MetadataProvider` trait
   from MAR-006.
2. Add an async HTTP client dependency (e.g. `reqwest`) — confirm the
   current recommended feature set (rustls vs. native-tls, matching
   ADR-002's tokio commitment) against the crate's own docs rather than
   assuming defaults.
3. Add a TMDb API credential field to `Config` (additive, per MAR-002).
   Confirm TMDb's current authentication scheme (API key vs. read
   access token) against its own docs before implementing — don't assume
   which one is current. Never log the credential value.
4. Map TMDb's response schema into the shared `ProviderSearchResult`/
   `ProviderMetadata` types — no TMDb-specific field names leaking into
   the shared types.
5. `ProviderError` mapping covering at minimum: not-found, invalid
   credential, and rate-limited — as distinct variants, not one generic
   failure.

**Design decisions**

- **Tests must never make a real network call.** Use a local mock HTTP
  server (e.g. `wiremock`) with canned TMDb-shaped JSON fixtures. This
  keeps the test suite deterministic and independent of an API key or
  internet access being available wherever it's run — including this
  harness's own CI-equivalent (`scripts/verify.sh`).
- Establish the HTTP client setup here in a way MAR-008/009 can reuse
  (a shared HTTP client construction helper, not three independently
  configured `reqwest::Client`s) — check with whoever picks up
  MAR-008/009 rather than assuming this automatically happens.

**Out of scope for MAR-007**

- Any real network call in the test suite
- Caching fetched metadata — MAR-011
- Wiring into the scanner or any API endpoint — no caller exists yet
- Downloading poster/backdrop image bytes — this task only captures a
  URL reference in `ProviderMetadata`, not the image itself

**Acceptance criteria**

- [ ] `cargo build --workspace`, `clippy -D warnings`, `fmt -- --check`
      all pass
- [ ] No test makes a real network call — confirmed via a mock HTTP
      server with TMDb-shaped fixtures
- [ ] Named tests (ADR-013) covering: a successful search, a successful
      fetch-by-id, a not-found response, an invalid-credential response,
      a rate-limited response — each mapping to its own distinct
      `ProviderError` variant — and a malformed/unexpected response
      shape not panicking
- [ ] `.agent/context.md` updated describing the provider, the confirmed
      auth scheme actually implemented, and the shared HTTP client setup
      MAR-008/009 are expected to reuse
- [ ] Nothing under "Out of scope" implemented

**Key constraints from existing ADRs**

- ADR-002: HTTP client choice must fit the tokio async runtime
- ADR-005: pluggable provider trait, additive
- ADR-006: `thiserror` for provider errors, no `anyhow` in core
- ADR-012: don't name TMDb beyond what's genuinely needed for the
  module's own identity; never log the API credential
- ADR-013: test list above is mandatory absent explicit permission to
  drop one

**Dependencies**

- MAR-006 (`MetadataProvider` trait, shared types, `ProviderError`)
- MAR-002 (`Config` — this task adds a TMDb credential field to it)

---

### MAR-008: TVDb integration — pending

**Context**

Implements MAR-006's `MetadataProvider` trait for TV metadata. **TVDb's
authentication is meaningfully different from TMDb's** — where TMDb
typically uses a simple static key/token on each request, TVDb's current
API generally requires an explicit login step that exchanges an API key
for a short-lived bearer token, which then needs to be refreshed
periodically. Confirm the exact current auth flow against TVDb's own
docs before implementing — do not assume it mirrors TMDb's simpler
pattern just because MAR-007 was implemented first.

**Description**

1. Implement `TvdbProvider` implementing the `MetadataProvider` trait.
2. Add TVDb API key/credential fields to `Config` (additive — extends
   MAR-002's config system, doesn't modify existing fields). Never log
   the credential value.
3. Implement the login/token-exchange step, and token refresh when the
   token expires — confirm the actual expiry/refresh mechanism from
   current docs rather than guessing an interval.
4. Map TVDb's response schema into the shared `ProviderSearchResult`/
   `ProviderMetadata` types — no TVDb-specific fields or nesting leaking
   into the shared types.
5. `ProviderError` mapping for TVDb-specific failure modes, including a
   distinct variant for an expired/invalid token so a future caller can
   distinguish "needs re-auth" from "genuinely not found."

**Out of scope for MAR-008**

- Any real network call in tests — see Acceptance Criteria
- Caching — MAR-011
- Wiring into any caller — none exists yet

**Acceptance criteria**

- [ ] `cargo build --workspace`, `clippy -D warnings`, `fmt -- --check`
      all pass
- [ ] No test makes a real network call — mock HTTP server with
      TVDb-shaped fixtures, including a fixture for the login/token
      exchange itself, not just the metadata endpoints
- [ ] Named tests (ADR-013) covering: successful login/token exchange,
      successful search, successful fetch-by-id, an expired/invalid
      token producing its own distinct `ProviderError` variant, a
      not-found response, and automatic token refresh being exercised
      by a test (not just implemented and assumed to work)
- [ ] `.agent/context.md` updated describing the provider, the
      confirmed auth flow actually implemented, and the token-refresh
      approach
- [ ] Nothing under "Out of scope" implemented

**Key constraints from existing ADRs**

- ADR-005: pluggable provider trait, additive
- ADR-006: `thiserror` for provider errors, no `anyhow` in core
- ADR-012: don't name TVDb beyond what's genuinely needed for the
  module's own identity; never log the API credential
- ADR-013: test list above is mandatory absent explicit permission to
  drop one

**Dependencies**

- MAR-006 (`MetadataProvider` trait, shared types, `ProviderError`)
- MAR-002 (`Config` — this task adds TVDb credential fields to it)

---

### MAR-009: MusicBrainz integration — pending

**Context**

Implements MAR-006's `MetadataProvider` trait for music metadata.
MusicBrainz differs from TMDb/TVDb in two important ways: it requires no
API key (open access), but its usage policy strictly requires a
descriptive `User-Agent` header identifying the calling application, and
enforces a real rate limit that must be respected — not just "good
practice" the way pacing requests is for the other two providers.
Confirm the current exact rate limit and `User-Agent` policy against
MusicBrainz's own documentation before implementing; don't assume a
specific number from memory, since usage policies do change.

**Description**

1. Implement `MusicBrainzProvider` implementing the `MetadataProvider`
   trait from MAR-006.
2. Add an HTTP client dependency if not already added by MAR-007/008 —
   reuse the same one across all three providers rather than introducing
   a second HTTP client crate.
3. Set a descriptive `User-Agent` header on every request identifying
   Mariner (application name + version, and ideally a contact URL, per
   MusicBrainz's stated policy) — confirm the exact required format
   against current MusicBrainz docs rather than guessing at a plausible-
   looking string.
4. Implement request throttling/pacing to stay within whatever the
   confirmed current rate limit is — a simple sequential delay between
   requests is sufficient for this task; a more sophisticated token-
   bucket approach is not required unless the confirmed limit needs it.
5. Map MusicBrainz's data model (releases, recordings, artist credits —
   a deeper hierarchy than movie/TV metadata) into the shared,
   flat `ProviderSearchResult`/`ProviderMetadata` types from MAR-006.
   Don't leak MusicBrainz-specific terminology or nesting into the
   shared types — that boundary is the entire point of MAR-006's design.
6. `ProviderError` mapping for MusicBrainz-specific failure modes (rate
   limit exceeded should map to a distinct variant future callers can
   retry against, not the same generic failure as a genuine not-found).

**Out of scope for MAR-009**

- Any real network call in the test suite — see Acceptance Criteria
- Caching — MAR-011
- Wiring into the scanner or any caller — none exists yet

**Acceptance criteria**

- [ ] `cargo build --workspace`, `clippy -D warnings`, `fmt -- --check`
      all pass
- [ ] No test makes a real network call — use a local mock HTTP server
      (same approach as MAR-007/008) with canned MusicBrainz-shaped
      response fixtures
- [ ] Named tests (ADR-013) covering: a successful search, a
      successful fetch-by-id, a not-found response, a rate-limit
      response mapping to its own distinct `ProviderError` variant, and
      a malformed/unexpected response shape not panicking
- [ ] A test confirms the `User-Agent` header is actually sent with every
      request (inspect the mock server's received request, don't just
      assert the code compiles)
- [ ] `.agent/context.md` updated describing the provider, the
      confirmed rate limit and `User-Agent` policy actually implemented
      against, and the pacing approach used
- [ ] Nothing under "Out of scope" implemented

**Key constraints from existing ADRs**

- ADR-005: implements the pluggable provider trait — additive, no
  changes to `core`'s scan/library logic
- ADR-006: `thiserror` for provider errors, no `anyhow` in core
- ADR-012: don't name MusicBrainz beyond what's genuinely needed for
  the module's own identity
- ADR-013: test list above is mandatory absent explicit permission to
  drop one

**Dependencies**

- MAR-006 (`MetadataProvider` trait, shared types, `ProviderError`)

---

### MAR-010: NFO file import/export — pending

**Context**

MAR-006 defines the pluggable `MetadataProvider` trait and shared types
(`ProviderMetadata`, `ProviderError`) for external search-based providers.
NFO files are a different kind of metadata source: XML sidecar files
(`movie.nfo`, `episode.nfo`) sitting next to a media file on disk, used by
Kodi, Jellyfin, and others. There's no "search" step — you already know
exactly which file's NFO to read or write, because it lives right next to
the media file. This task gives Mariner two things: the ability to read
metadata another tool already wrote (import, for portability from
existing Jellyfin/Kodi libraries), and the ability to write metadata back
out in the same format (export, so other tools can read what Mariner
knows).

**Description**

1. Add an `nfo` module in `mariner-core` (not a `MetadataProvider` impl —
   the trait's search/fetch-by-id shape doesn't fit "read the file that's
   already sitting right here"). Two functions:
   - `import(nfo_path: &Path) -> Result<ProviderMetadata, NfoError>` —
     parses an existing NFO file into the same shared `ProviderMetadata`
     struct MAR-006 defined, so downstream code never needs to care
     whether metadata came from TMDb or a sidecar file.
   - `export(nfo_path: &Path, metadata: &ProviderMetadata) -> Result<(), NfoError>`
     — writes a valid NFO XML file for the given metadata.
2. Add an XML parsing/writing dependency (e.g. `quick-xml` with serde
   support) — confirm the exact crate and current version against its
   own docs before committing to an API shape; don't assume a method
   signature from memory.
3. Support the common Kodi/Jellyfin-compatible NFO schema for movies at
   minimum (`<title>`, `<year>`, `<plot>`, `<runtime>` or equivalent) —
   TV-episode NFO schema can follow in a later task if the shapes differ
   meaningfully; note that explicitly rather than silently only handling
   movies.
4. `NfoError` via `thiserror`: malformed XML, missing required fields,
   and file I/O failure should all be distinct, named variants — not one
   generic "parse failed" catch-all.

**Design decisions — read before writing any file-write code**

- **`export`'s target path must always be derived deterministically from
  the media item's own known path** (same directory, same base name,
  `.nfo` extension) — never from any path or filename found inside
  parsed NFO content itself, whether from `import` or elsewhere. This
  task is the first one in the project that writes files into the
  user's actual media library directories, not just the SQLite database
  — treat any path used for writing with the same care as user input in
  a security-sensitive context, since a maliciously crafted upstream
  file could otherwise be used to trick the exporter into writing
  somewhere unintended.
- **Open question, not a decision for this task to make silently:**
  should NFO export ever run automatically as part of a routine scan, or
  should it always be an explicit, opt-in action? ADR-011
  (human-in-the-loop) lists database/prod/commit actions explicitly, but
  writing files into a user's media library is arguably the same spirit
  of "don't silently modify things the person cares about." This task
  should implement `export` as a standalone function callable on demand —
  it should **not** wire itself into the scanner or any automatic trigger.
  Whether export ever becomes automatic is a product decision for a
  later task, not something to decide implicitly here.

**Out of scope for MAR-010**

- Wiring `import`/`export` into the scanner or any API endpoint — no
  caller exists yet
- TV-episode-specific NFO schema, if it meaningfully differs from movies
  — flag as a gap, don't guess at a merged schema
- Any automatic/scan-triggered export — see the design decision above
- Caching imported metadata into `media_metadata` — that's MAR-011

**Acceptance criteria**

- [ ] `cargo build --workspace`, `clippy -D warnings`, `fmt -- --check`
      all pass
- [ ] Named tests (ADR-013), using real XML fixture files (no network
      involved, unlike MAR-007/008/009):
  - [ ] `import` correctly parses a well-formed NFO file into
        `ProviderMetadata`
  - [ ] `export` writes a file that, when immediately `import`-ed again,
        round-trips to equivalent data
  - [ ] Malformed XML produces a named `NfoError` variant, not a panic
  - [ ] A NFO file missing a required field produces a named error, not
        a silently-defaulted/guessed value
  - [ ] `export`'s target path is verified to be derived from the given
        media path, not from anything inside the metadata being written
        — write a test that attempts to smuggle a path-like value into a
        metadata field and confirms it has no effect on where the file
        is written
- [ ] `.agent/context.md` updated describing the NFO module, the schema
      fields supported, and the deliberately-not-automatic export design
- [ ] Nothing under "Out of scope" implemented

**Key constraints from existing ADRs**

- ADR-006: `thiserror` for `NfoError`, no `anyhow` in core
- ADR-011: export must not be wired to any automatic trigger — see design
  decision above
- ADR-012: don't name Kodi/Jellyfin/the XML crate in in-code comments
  beyond what's genuinely needed to understand the code
- ADR-013: test list above is mandatory absent explicit permission to
  drop one

**Dependencies**

- MAR-006 (`ProviderMetadata` shared type this task populates)

---


- MAR-011: Local metadata cache layer
- MAR-012: Manual metadata override/editing
- MAR-013: REST API scaffolding + OpenAPI spec
- MAR-014: Library browsing endpoints
- MAR-015: Search endpoints
- MAR-016: Collections and playlists
- MAR-017: Smart playlist logic
- MAR-018: Direct play streaming endpoint
- MAR-019: Software transcoding fallback (ffmpeg pipeline)
- MAR-020: Hardware transcoding integration (first backend)
- MAR-021: Subtitle extraction (embedded)
- MAR-022: Subtitle format conversion (WebVTT)
- MAR-023: Adaptive bitrate streaming (HLS)
- MAR-024: Playback session/resume state tracking
- MAR-025: Authentication system
- MAR-026: Multi-user support + per-user libraries
- MAR-027: Parental controls
- MAR-028: Remote access (no vendor relay)
- MAR-029: Guest/public sharing links
- MAR-030: Web UI — library browsing
- MAR-031: Web UI — playback
- MAR-032: Web UI — admin/settings
- MAR-033: Public API documentation for third-party clients
- MAR-034: Chromecast casting support
- MAR-035: Docker packaging
- MAR-036: Single-binary build pipeline
- MAR-037: Donation/support page setup
- MAR-038: Contribution guidelines + open source licensing setup
- MAR-039: Benchmark suite (scan speed, idle RAM) vs Jellyfin

## Done
- MAR-001: Project scaffolding and repo structure
- MAR-002: Core configuration system
- MAR-003: SQLite schema design (media, users, libraries)
- MAR-003-1: Codify repository-pattern convention (ADR-014)
- MAR-004: File system scanner
- MAR-005: File change detection / incremental rescans
