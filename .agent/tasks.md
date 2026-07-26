# Task Queue

## Active

MAR-004 is the next pending task.

## Backlog

### MAR-004: Filesystem scanner engine — pending

**Context**

MAR-003 defines `libraries` and `media_items`. This task builds the
engine that walks a library's root path(s) (from `Config.libraries`) and
populates `media_items` with what it finds. It does not fetch metadata
and does not yet handle files disappearing or changing — those are
MAR-006+ and MAR-005 respectively. This is the first scan only: discover
files, record them.

**Description**

1. Add a scanner module in `mariner-core` (e.g. `src/scanner.rs`) with an
   async `scan_library(library: &Library, pool: &SqlitePool) -> Result<ScanReport, ScanError>`
   or similar shape — pick a signature that fits how `mariner` will call
   it, but keep the scanner itself free of any HTTP/Axum concerns.
2. Walk the library's root path recursively. Filter by extension
   according to the library's `type` (movie/tv → video extensions;
   music → audio extensions) — use a small hardcoded extension list per
   type; don't reach for a media-detection crate here, that's more
   machinery than this task needs.
3. Skip hidden files/directories (dotfiles) and skip symlink loops —
   don't follow a symlink back into an already-visited directory.
4. For each discovered file not already in `media_items` (per the
   `UNIQUE(library_id, path)` constraint from MAR-003), insert a row with
   its path, size, and mtime (Unix seconds, per MAR-003's convention).
5. Return a `ScanReport` (or similar) summarizing what happened — files
   found, files newly inserted, files skipped, errors encountered per
   file (a single unreadable file should not abort the whole scan — log
   and continue, per-file errors accumulate into the report rather than
   propagating as a hard failure).

**Design decisions**

- **This task only handles new files.** If a file is already in
  `media_items` (same `library_id` + `path`), leave its row untouched —
  don't check whether its size/mtime changed. That comparison, and what
  to do about it, is MAR-005's job. Keep this task's logic to "is this
  path already a row: yes → skip, no → insert."
- **No deletions of any kind in this task.** A file that's no longer on
  disk but still has a `media_items` row is not this task's concern —
  don't remove rows for missing files here. That's a genuinely
  destructive operation and belongs in MAR-005, which is designing a
  deliberate (non-silent) approach for it (per ADR-011).
- **A single unreadable file/directory (permission denied, broken
  symlink) should not fail the whole scan.** Record it in the scan
  report's error list and continue to the next entry.

**Out of scope for MAR-004**

- Any change-detection logic for already-known files — MAR-005
- Any deletion or "missing file" handling — MAR-005
- Metadata fetching — MAR-006 onward
- File watching / live monitoring — not currently planned at all
- Content hashing for duplicate/move detection — not in scope

**Acceptance criteria**

- [ ] `cargo build --workspace`, `clippy -D warnings`, and
      `fmt -- --check` all pass
- [ ] Named tests (ADR-013) covering, using a temp directory fixture:
  - [ ] A library with a mix of matching and non-matching extensions only
        inserts rows for the matching ones
  - [ ] Hidden files/directories are skipped
  - [ ] Running the scan twice on an unchanged directory does not insert
        duplicate rows (the `UNIQUE(library_id, path)` constraint holds,
        and the scanner itself doesn't even attempt a duplicate insert)
  - [ ] A file in a subdirectory the scanner can't read (simulate
        permission denial) is recorded as an error in the scan report,
        and the rest of the scan still completes
  - [ ] Two different libraries scanning overlapping directory
        structures don't cross-contaminate each other's `media_items`
        rows
- [ ] `.agent/context.md` updated describing the scanner's location,
      what it does and explicitly does not do yet (change detection,
      deletion handling), and the extension-list approach per library
      type
- [ ] Nothing under "Out of scope" implemented
- [ ] In-code comments stay short (ADR-012); no need to name TMDb/TVDb/
      any external service anywhere in this task's code, since none of
      that is touched yet

**Key constraints from existing ADRs**

- ADR-006: `thiserror` for `ScanError`, no `anyhow` in `mariner-core`
- ADR-011: no deletion logic in this task, full stop
- ADR-013: the test list above is mandatory unless you request and get
  explicit permission to drop one

**Dependencies**

- MAR-003 (`libraries`, `media_items` schema, the uniqueness constraint)
- MAR-002 (`Config.libraries` supplies the paths to scan)

---

### MAR-005: File change detection / incremental rescans — pending

**Context**

MAR-004 only inserts new files. Real libraries change over time — files
get re-encoded (same path, different size/mtime), and files get deleted
or moved. This task makes rescans smart about both, without silently
destroying data.

**Description**

1. Extend the scan flow so that for each discovered file already present
   in `media_items`: compare stored `size`/`mtime` against the current
   filesystem values. If unchanged, do nothing. If changed, update the
   row's `size`/`mtime` — and nothing else. Do **not** touch or
   invalidate the file's `media_metadata` row(s) as a side effect of this
   update; a re-encoded file's TMDb match and any manual overrides should
   survive a routine mtime change untouched.
2. Add handling for files that are in `media_items` but no longer found
   on disk during a rescan. Per ADR-011, do not hard-delete these rows.
   Add an additive migration to `media_items`: a nullable `missing_since`
   timestamp column (Unix seconds, `NULL` when the file is present).
   When a rescan doesn't find a previously-known file, set
   `missing_since` to the current time instead of deleting the row. If a
   file that was marked missing reappears in a later scan (same
   `library_id` + `path`), clear `missing_since` back to `NULL`.
3. Return an updated `ScanReport` shape (or extend MAR-004's) that also
   reports: files updated (changed size/mtime), files newly marked
   missing, and files that reappeared.

**Out of scope for MAR-005**

- Any actual purge/permanent-deletion flow for long-missing items — that
  needs its own deliberate, confirmation-gated design and isn't
  scheduled as a numbered task yet; flag it as a gap rather than
  inventing one here
- Detecting a moved-but-otherwise-identical file (i.e. recognizing that
  a "new" file at a different path is actually a relocation of a
  "missing" one via content hash or similar) — treat a move as a
  deletion-marker plus a separate new insert, for now
- Any change to the `media_metadata` schema or logic — this task only
  guarantees MAR-004/005's filesystem-tracking logic doesn't disturb it

**Acceptance criteria**

- [ ] `cargo build --workspace`, `clippy -D warnings`, and
      `fmt -- --check` all pass
- [ ] Named tests (ADR-013) covering:
  - [ ] An unchanged file produces no update (verify via an unchanged
        `updated_at`/row-version if you track one, or by asserting the
        stored size/mtime match without a write occurring)
  - [ ] A file with a changed size/mtime gets its `media_items` row
        updated, and an existing `media_metadata` row for that item is
        completely untouched afterward — this is the test that proves
        the "don't invalidate metadata on file change" decision actually
        holds
  - [ ] A file removed from disk gets `missing_since` set, and its row
        is **not** deleted, and its `media_metadata` row (if any) is
        also not deleted
  - [ ] A file previously marked missing that reappears on a later scan
        has `missing_since` cleared back to `NULL`
- [ ] The new `missing_since` migration is a separate, additive migration
      file from MAR-003's original schema migration — don't rewrite
      MAR-003's migration in place
- [ ] `.agent/context.md` updated describing the missing-file handling
      approach and why it's soft (per ADR-011), plus the new column
- [ ] Nothing under "Out of scope" implemented

**Key constraints from existing ADRs**

- ADR-011: the entire missing-file design in this task exists because of
  this rule — don't let a future refactor "simplify" it back to a hard
  delete
- ADR-013: test list above is mandatory absent explicit permission to
  drop one

**Dependencies**

- MAR-004 (the base scan loop this task extends)
- MAR-003 (`media_items` schema — this task adds one additive column to
  it)

---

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

- MAR-007: TMDb integration
- MAR-008: TVDb integration
- MAR-009: MusicBrainz integration
- MAR-010: NFO file import/export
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
