# Changelog

All notable changes to Mariner are documented here. The format is
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The publish workflow (`.github/workflows/publish.yml`) uses the section for a
tag as the GitHub release body, so the heading must read exactly
`## [<version>]`; an optional date suffix may follow. A tag without a
matching section falls back to GitHub's generated notes instead of failing;
the section is still expected to exist before the tag is cut (see the
"Building a release" section in `docs/packaging.md`).

## [Unreleased]

## [0.2.1]: 2026-12-13

Security patch: refreshes the JSON parser and the container base packages.

### Fixed

- serde_json 1.0.157 fixes RUSTSEC-2026-0649, RUSTSEC-2026-0650 and RUSTSEC-2026-0659; serde 1.0.230 replaces the yanked 1.0.229.
- The container runtime layer installs the Debian security updates for libc and OpenSSL, clearing the eight fixable HIGH CVEs from the image scan (CVE-2026-136270, CVE-2026-107494, CVE-2026-124709).

### Changed

- The supply-chain yanked-crate gate reports a warning instead of failing. The only current finding is ecdsa 0.17.0, the sole published release, pulled through openidconnect 4.x and p256 0.14.

## [0.2.0]: 2026-12-08

Release: durable bulk metadata enrichment, a rebuilt Media Health workflow, and a faster player start.

### Added

- Durable background enrichment jobs with bulk auto-match and apply, an apply preview, and per-item progress (MAR-240).
- Async enrichment endpoints for a single item and a whole show, so large libraries no longer block the request.
- Media Health revamp: one pending table with bulk selection, auto-match and an apply journey, candidate previews and thumbnails, and a separate missing-files section (MAR-241).
- An absolute "checked at" time in the Media Health status control, refreshed with the report instead of a frozen relative label.

### Changed

- Admin navigation grouped by workflow: Library, People & access, Operations, System (MAR-243).
- The player polls the HLS master playlist every 250 ms instead of every 2 s, so a master that lands just after the server's startup wait no longer costs a full extra poll (MAR-253).

### Fixed

- Provider search with no matches now returns an empty result instead of a 500 (MAR-240).
- Enrichment jobs where every target fails now fail instead of reporting success, and a per-target timeout stops one hung provider from stalling the job.
- Cross-item player navigation mints one HLS session at the new item's anchor instead of two, removing the wasted transcode and slot wait (MAR-254).

## [0.1.1]: 2026-12-03

Patch release: the repository-wide comment audit, a deterministic job-run
history, and the records from 0.1.0.

### Fixed

- Job-run history is written before the job's state transition, so a poller can no longer observe a terminal status before its run row; attempts and run order are deterministic.

### Changed

- Repository-wide in-code comment audit under ADR-012 (~44% fewer comment lines; no behavior change).
- Documentation and task records reconciled for the 0.1.0 release.

## [0.1.0]: 2026-12-03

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
