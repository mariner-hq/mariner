# Task Queue

## Active

**Nothing**

## Backlog

### MAR-010: NFO file import/export — done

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

- MAR-006-1: Extended metadata fields (genres, cast/crew)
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
- MAR-010: NFO file import/export
- MAR-002: Core configuration system
- MAR-003: SQLite schema design (media, users, libraries)
- MAR-003-1: Codify repository-pattern convention (ADR-014)
- MAR-004: File system scanner
- MAR-005: File change detection / incremental rescans
- MAR-006: Metadata provider interface (pluggable agents)
- MAR-007: TMDb integration
- MAR-008: TVDb integration
- MAR-009: MusicBrainz integration
