# Changelog

All notable changes to Mariner are documented here. The format is
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The publish workflow (`.github/workflows/publish.yml`) uses the section for a
tag as the GitHub release body, so the heading must read exactly
`## [<version>]` — an optional ` — YYYY-MM-DD` may follow. A tag without a
matching section falls back to GitHub's generated notes instead of failing;
the section is still expected to exist before the tag is cut (see the
"Building a release" section in `docs/deployment.md`).

## [Unreleased]

## [0.1.1] — 2026-12-03

Patch release: the repository-wide comment audit, a deterministic job-run
history, and the records from 0.1.0.

### Fixed

- Job-run history is written before the job's state transition, so a poller can no longer observe a terminal status before its run row; attempts and run order are deterministic.

### Changed

- Repository-wide in-code comment audit under ADR-012 (~44% fewer comment lines; no behavior change).
- Documentation and task records reconciled for the 0.1.0 release.

## [0.1.0] — 2026-12-03

First release: a self-hosted media server for movies, TV, and music.

### Added

- Media libraries with scanning, incremental rescans, NFO import/export, and
  metadata from TMDb, TVDb, MusicBrainz, iTunes, and Wikipedia.
- Playback: direct play, remux, and HLS transcoding with hardware
  encode/decode (VAAPI, QSV, NVENC), subtitles, trickplay previews, and
  intro/credits markers.
- Accounts and access: profiles, parental controls, guest sharing, and
  per-library permissions.
- Downloads, watch parties, themes, collections, smart playlists, and search.
- Administration: library management, metadata edits, duplicate review,
  scheduled tasks, a live job queue, backups and restore, an activity feed,
  and settings.
- Release integrity: CycloneDX SBOMs, container vulnerability scanning,
  keyless image signatures, SHA-256 checksums, and signed release files.
- Secret scanning and static analysis in CI.
- Rust edition 2024 across the workspace.

### Notes

- This is the first release. Pre-release development databases are not a
  supported upgrade path; start from a fresh database or a verified backup.
- The published container image is linux/amd64.
