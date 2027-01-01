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

## [0.6.0]

### Added

- In the web player, switch audio tracks, browse episodes or jump to the previous or next episode during solo playback. Automatic subtitles follow the selected audio language.
- Set when a title enters Continue Watching and when it counts as finished for each profile. Mark movies and episodes as watched or reset progress while keeping lifetime plays.
- Approve TV sign-in from a phone with a single-use code. Sign out everywhere from Your devices.
- Native TV players can request temporary access to seek through direct streams and remuxed video.
- Read release notes in What's New and find GitHub and sponsorship links in the app.

### Changed

- Setup now applies to the whole server. Only one person can create the first administrator account, even if two people register at once.
- Browsing loads more titles as you scroll. Returning to a list restores loaded pages, and refreshing removes stale results.

### Fixed

- A failed restore requires a new request, protecting later changes from an unintended retry. Incomplete library scans preserve item identities and playback history.
- Temporary session refresh failures keep the web player open. Failed changes no longer appear successful.
- Playback saves continue across player updates. Home reflects confirmed progress, and a late pause no longer replaces a completed play.
- Solo and watch party playback start faster, and stalled streams release transcoding capacity.

### Upgrade notes

Back up the database and configuration before starting 0.6.0. Startup applies migrations automatically. Administrators with no libraries may be asked to finish or skip setup.

Breaking API change: update clients before upgrading. Under `/api/v1`, GET requests to `/shows`, `/artists`, `/artists/{id}/albums`, `/downloads`, `/admin/downloads`, `/sessions` and `/me/sessions` now return page objects instead of arrays. Read `items` and advance `offset` by the number of items received while `has_more` is true. Pages default to 20 items and allow up to 100.

Artist details and marker status now limit embedded albums and failed seasons. Pending enrichment no longer accepts a zero limit to fetch all results.

To roll back, stop the server, keep the upgraded database separate, restore the pre-upgrade database and configuration together, then start the previous binary. Changes made after the backup will be lost.

## [0.5.0]

### Added

- Movie pages suggest related titles using franchise, cast, genre and regional context. Equivalent editions share one place in the results.
- Show, season and episode pages suggest related series using cast, genre and regional context. Repeated episode credits count once per series.
- Playback progress syncs across devices. Resetting progress keeps lifetime plays, and finishing a rewatch counts again.
- Downloads can resume after a server restart. Clients can retry or cancel an individual attempt and verify the file before appending bytes.
- Signed-in clients can request smaller posters, backdrops, stills and headshots with `?size=thumb`.

### Changed

- Applying a new metadata match clears obsolete provider details together while keeping local edits, favorites and playback history. Incomplete show replacements leave the previous match intact.
- Development images use commit tags. Stable releases update `latest`.
- Series and season cast lists use billing order when actors have the same number of appearances.
- Watch parties retry failed room updates after reconnecting, so a missed pause can recover even when the room stays quiet.
- Related movies avoid repeated searches in sparse libraries. Busy download requests now include a `Retry-After` hint.

### Upgrade notes

Back up the database and configuration before starting 0.5.0. Startup applies migrations automatically. Monthly playback totals reconstructed from older history are approximate. A restart expires temporary download tickets and playback ownership. Clients must authorize downloads again and discard partial bytes if the file validator changes.

For rollback, stop the server, restore the pre-upgrade data and configuration together, then start the previous binary. Changes after the backup will be lost. Keep the upgraded database separate.

## [0.4.3]: 2026-12-21

Patch release: listing payloads shrink to summary cards, genres consolidate into a canonical localized taxonomy, and the release SBOM upload avoids filename collisions.

### Changed

- Listing and home responses now use summary card DTOs instead of embedding full TV season and episode subtrees and per-item cast/crew arrays; TV entries carry `episode_count` (MAR-398).
- Full metadata, credits, seasons, and episodes remain on item, show, and season detail endpoints. Listing endpoints keep their list-specific context fields and favorited/playback state (MAR-398).
- The web client now consumes the generated summary card shapes; person-credit role lines no longer depend on listing cast/crew arrays (MAR-398).
- Genres now use a compiled canonical taxonomy with stable ASCII keys and canonical English names, seeded at boot; provider genres resolve through persisted provider bindings and canonical keys, with open-tail keys for provider-specific labels (MAR-399).
- Genre API responses expose the stable key, and the web UI localizes genre labels in all six shipped languages with canonical English fallback (MAR-399).
- MusicBrainz genre tags map through curated genre MBIDs (MAR-399).

### Fixed

- Fixed oversized listing payloads and retained memory by removing full episode hydration, deep cloning, and credit serialization from listing paths (MAR-398).
- Fixed duplicate and mixed-language genres by consolidating provider and language variants into one canonical genre concept with merged counts (MAR-399).
- Fixed release SBOM artifact upload filename collisions in the publish workflow.

### Notes

- New migration `20261221000001_genre_taxonomy.sql` rebuilds the genre tables. Existing genre tags and genre provider bindings are cleared on upgrade; the compiled catalog is seeded at boot and re-enrichment repopulates item genre tags. Other user data, playback state, favorites, collections, and metadata are preserved.
- Listing DTOs changed shape from full nested entries to summary cards; regenerate API clients from `openapi/spec.json`.

## [0.4.2]: 2026-12-20

Patch release: fixes scan probe finalization and queue filtering, keeps large libraries probing without hitting the job cap, and corrects scan completion and setup provider-key state.

### Changed

- Scan-fed probing now runs as one bulk `probe_scan` job per library scan, paging the durable pending set with shared probe concurrency, full progress, cancellation, and restart recovery (MAR-388).
- Probe runs finalize with accepted-work counters and an explicit enqueue seal; terminal progress publishes after persisted status writes (MAR-386, MAR-387).

### Fixed

- Fixed admin Queue status filtering failing with an ambiguous `status` column when jobs join media metadata (MAR-385).
- Fixed libraries staying at "Reading codec info" when a probe run could not enqueue all candidates, and re-enabled rescans once work drains (MAR-386).
- Fixed scan UI showing Complete and checkmarks while background enrichment or probing was still running; setup scan now treats finishing as in progress (MAR-387).
- Fixed large first scans dropping probe candidates above the 1,000-job queue cap (MAR-388).
- Fixed setup wizard showing environment-variable, file, or database provider keys as unset; keys now report source and stored credential state, with loading/error handling and override hints (MAR-389).
- Fixed cancelled bulk probe handlers that exceed the queue unwind grace leaving a library stuck at running; a reservation guard now releases pending work and finalizes cancelled.

### Notes

- No new migrations. Existing 0.4.x databases upgrade forward without data loss.

## [0.4.1]: 2026-12-20

Patch release: chunked show enrichment keeps the write actor responsive and prevents long show writes from stopping it at the command timeout.

### Changed

- Show enrichment now writes the show and seasons first, then episodes in bounded 20-episode chunks, then reconciles provider gap rows in one final transaction. A failed, aborted or timed-out chunk leaves the previous gap rows intact.
- The write actor no longer batches high- and low-priority commands in the same transaction, and show-enrichment phases run as exclusive low-priority batches so interactive writes run between them.
- Write-actor logs now distinguish command timeouts from connection failures.

### Fixed

- Fixed long TV-show enrichment, such as shows with hundreds of episodes, stopping the write actor after the 30-second command timeout and leaving writes returning 503 until restart.
- Fixed interactive HTTP writes waiting behind bulk background transactions.

### Notes

- No new migrations. Existing 0.4.0 databases upgrade forward without data loss.

## [0.4.0]: 2026-12-19

Release: Hearth redesign, multilingual UI, HDR tone mapping, supervised HLS and media lifecycles, metadata language and title identity, and hardened authentication, database, and release tooling.

### Added

- Hearth UI redesign with palette themes and Port Light onboarding (PR #55).
- Multilingual web UI with English, French, German, Arabic, Spanish, and Portuguese catalogs, RTL support for Arabic, device language detection via `Accept-Language`, a per-profile interface language override, and a server-wide default language (MAR-185).
- HDR tone mapping: HDR sources tone-map to BT.709 SDR by default on HLS, direct transcode, and prepared downloads; explicit `hdr=true` requests hardware HEVC/AV1 HDR output for streaming and capable HDR downloads, with delivered-range metadata and a player quality indicator (MAR-218).
- Bitmap subtitle burn-in for PGS/DVD tracks across HLS, guest, party, and prepared downloads, using CPU frame overlay plus hardware encoding, with subtitle track grouping in the player (MAR-263).
- Bearer-token authentication for native clients and API consumers, with optional authentication on boot metadata and bearer precedence over session cookies (MAR-265).
- Per-library content and metadata language, localized metadata fields, alternate-title search, and transliteration for non-Latin libraries (MAR-264, MAR-221, MAR-222).
- HLS lifecycle supervisor: two-signal producer stall watchdog, video-only HLS variants, completed-output reuse, lookahead pacing, per-session and global disk budgets, and web player recovery for evicted segments (MAR-268, MAR-269, MAR-275).
- Shared `[streaming]` lifecycle configuration (`acquire_timeout_seconds`, `startup_timeout_seconds`, `producer_stall_timeout_seconds`, `direct_transcode_max_concurrent`, `tonemap_enabled`), plus `hls.hdr_output_video_codec` and HLS budget settings, exposed in admin settings (MAR-262, MAR-218, MAR-275).
- Scanner identity and health improvements: collision reporting for duplicate episode numbers, relink of moved or renamed files preserving metadata and playback state, episode metadata gap reporting, and scan cancellation (MAR-271, MAR-272, MAR-274, MAR-286).
- Cross-version upgrade fixtures, a migration-upgrade gate, a backup/restore drill in release smoke tests, a device playback acceptance matrix, and a production validation runbook (MAR-310, MAR-280, MAR-288).
- OpenAPI breaking-change gate comparing the spec against the base ref (MAR-289).
- Scheduled fuzz and chaos workflows in CI (MAR-276).

### Changed

- Web UI strings now come from per-locale catalogs with typed interpolation and document `lang`/`dir` updates (MAR-185).
- HLS and direct transcodes validate targets before acquiring slots, bound startup and stall timeouts, share a bounded 8 KiB stderr tail, and reap completed or failed children (MAR-260, MAR-262, MAR-279).
- Remux acquire exhaustion returns a retryable `503` instead of falling back to transcode (MAR-262).
- Marker episode responses use `show_title` instead of `show_name` (MAR-259).
- Session tokens are hashed at rest; write actor supervision fails readiness when it stops; HTTP drains before the write actor stops on shutdown (MAR-281, MAR-283, MAR-284).
- Session cookies derive `Secure` from the served scheme or `public_url` (MAR-282).
- Library scan start is atomic against concurrent triggers (MAR-270); SQLite foreign-key enforcement is asserted on every connection (MAR-277); the events sidecar uses a versioned migration ledger (MAR-285).
- Static runtime SQL in core models is converted to compile-time checked `sqlx` queries with refreshed offline metadata (MAR-278).
- Container images publish multi-arch `linux/amd64` and `linux/arm64` manifest lists; macOS single-binary builds compile again; the container runtime dependency layer explicitly upgrades `passwd`.
- Shipped migrations are immutable through an append-only checksum manifest and schema snapshot (MAR-267).
- Vitest and `@vitest/mocker` are updated to 4.1.12 for the two mocker advisories (MAR-375).

### Fixed

- The markers-status endpoint no longer returns 500 on show/episode marker lookups (MAR-259).
- Duplicate TV shows no longer multiply on rescan for non-ASCII titles after shared normalization and unique show identity (MAR-261).
- Missing files are excluded from continue-watching and up-next rails (MAR-273).
- The publish workflow scans per-architecture manifest digests.
- HLS variants for unprobed sources fall back to AAC re-encoding instead of silently dropping audio.
- The `rsa` advisory remains tracked as MAR-376 because the current `openidconnect` release still pins `rsa` 0.9 and no patched upstream release is available.

### Notes

- New migrations: `show_title_identity`, `library_language_and_localized_metadata`, `person_translations`, `scanner_identity_collisions_and_episode_gaps`, `hash_opaque_tokens`, `media_color_metadata`, and `download_hdr`; the events sidecar adds `activity_feed`. Existing databases upgrade forward without data loss, with upgrade fixtures covering 0.1.x/0.2.x and 0.3.0.
- Binary artifact names use the Rust target without the vendor component, for example `mariner-v0.4.0-x86_64-linux-gnu.tar.gz`.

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
