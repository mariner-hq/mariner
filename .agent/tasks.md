# Task Queue

## Active

*(No active tasks. Pick one from the backlog.)*

## Backlog
- MAR-002: Core configuration system
- MAR-003: SQLite schema design (media, users, libraries)
- MAR-004: Filesystem scanner engine
- MAR-005: File change detection / incremental rescans
- MAR-006: Metadata provider interface (pluggable agents)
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

### MAR-001: Project scaffolding and repo structure

**Description**

Bootstrap the Mariner Cargo workspace exactly as specified in
`.agent/decisions.md` ADR-001: a workspace root with three member crates
(`core`, `api`, `mariner`), where `mariner` is the single binary that will
eventually wire `core` and `api` together.

**Deliverables**

- Workspace root `Cargo.toml` with `[workspace]` resolver = "2", three members
- `crates/core` — lib crate with module doc comment, no dependencies
- `crates/api` — lib crate with module doc comment, axum + tokio deps
- `crates/mariner` — bin crate depending on core + api, prints start message
- `.gitignore` — target/, .env, OS/editor cruft
- `rust-toolchain.toml` — pins stable channel
- `LICENSE-MIT` — standard MIT license text
- `LICENSE-APACHE` — standard Apache 2.0 license text
- `README.md` — project name, description, license badges, early-dev status

**Notes**

- `cargo build --workspace` and `cargo check --workspace` could not be run
  in the agent sandbox (no Rust toolchain). Must be verified on the host
  before marking fully complete.
- No `unsafe`, no `unwrap()`/`expect()`, no fabricated values.
