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

### Changed

- Container image and `mariner-ffmpeg` artifact are published as multi-arch
  manifest lists (`linux/amd64` + `linux/arm64`) built on native runners, so
  Apple Silicon and ARM64 hosts build and run natively. Intel QSV packages
  stay amd64-only; arm64 carries VAAPI, V4L2-M2M, NVENC/NVDEC, and the
  software codecs.

### Fixed

- Single-binary builds compile on macOS: `drop_file_page_cache` uses the
  Linux-only `posix_fadvise` under `cfg(target_os = "linux")` and is a no-op
  elsewhere.
- Container runtime dependency layer explicitly upgrades `passwd` so Debian's
  fixed shadow-utils/login.defs CVE ships in the image.

## [0.3.0]: 2026-12-15

Release: fresh-install metadata without keys, scheduled metadata and artwork refresh, probe verdicts, provider attribution, and security hardening.

### Added

- Per-item probe verdicts (`media_probe_state`) exposed as `probe_state` / `probe_attempts` on the technical-info response, with the raw `probe_error` for admins (MAR-183).
- Guided provider setup in the first-run wizard and Settings, with live key validation, the TMDb API Read Access Token (v4) hint, and an opt-in TVmaze fallback for TV (MAR-244).
- Keyless installs stay presentable: movies and shows with filename titles appear in library, search and detail, and home explains when items have no metadata or artwork yet (MAR-244).
- Unmatched discovery filter in library and search, plus an unmatched bucket in Media Health (MAR-244).
- Hot provider configuration: provider keys, provider enable flags and metadata language apply without restart (MAR-244).
- Shared provider rate limiting with 429 fall-through and per-provider cooldown (MAR-244).
- Scheduled metadata and artwork refresh for matched movies and shows, with per-provider max ages, retry backoff, an admin status endpoint, and cached image eviction past the provider max age (MAR-246).
- In-app About/Credits page with the TMDb notice and logo, TVDb and TVmaze attribution, and a repository `NOTICE` (MAR-245).

### Changed

- Backups scrub secret settings, session tokens, share tokens and webhook configurations before storage, use restrictive file modes, and require those values to be recreated after restore (MAR-296).
- Rejected provider configuration changes fail closed and omit the provider from the active gateway instead of keeping the old credentials (MAR-296).
- The web app sends a stricter script CSP (`script-src 'self'`, `object-src 'none'`, `base-uri 'self'`), and the API reference loads the spec by URL (MAR-296).
- Party mode records playback status server-side for every connected seat, and the party player no longer writes playback state from the client (MAR-235).

### Fixed

- Unprobeable files no longer leave the player waiting on a null summary, and technical-info/subtitle reads stop re-enqueueing a probe for a terminal failure (MAR-183).
- The player polls a pending probe for up to a minute and shows the failed-probe reason when it gives up (MAR-183).
- Manual and bulk auto-enrichment no longer overwrite a verified metadata row with a filename fallback (MAR-250).
- ecdsa updated to 0.17.1 for RUSTSEC-2026-0675.

### Notes

- New migrations: `media_probe_state` and `metadata_refresh_state`. Existing databases upgrade forward without data loss.
- Linux artifact names no longer carry the Rust vendor component, for example `mariner-v0.3.0-x86_64-linux-gnu.tar.gz`.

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
