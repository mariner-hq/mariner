# Production library validation

This is the runbook and checked-in engineering record for validating a release
against an **external consumer deployment** — an operator-provided production
host and library, not a project-owned deployment, fixture, or shipped dataset.
The environment details and baseline numbers below are operator-provided notes
for that external deployment; the upstream project does not assume or ship a
production library. The operator's deployment currently runs **0.1.0**; the
v0.4.0 validation is an **in-place upgrade of that existing database and
library**, not a fresh database.

The deploy itself is owned by the consumer repository and is performed by the
operator. **No production action may be taken without explicit permission for
that specific run.** The actual post-v0.4.0 execution is tracked in **the Cycle
3 follow-up ticket** (blocked on the v0.4.0 release/deploy; tracked in the
project tracker).

## Pre-upgrade safety (required)

1. **Take a production backup while 0.1.0 is healthy.** Use the admin Backups
   page/API (`POST /api/v1/backups`), record the backup filename and size, and
   copy the backup file off the production host.
2. **Restore-drill the backup on a copy (never on production).** Start an
   isolated 0.1.0 instance (or copy the backup to a temp config directory),
   restore it, and verify the restored DB opens, `quick_check` is ok, and core
   row counts match the backup. Do not change the production database during
   the drill.
3. **Record the rollback point.** Note the current 0.1.0 image digest/tag and
   the backup file path. If the v0.4.0 upgrade fails, redeploy the 0.1.0 image
   with the original DB (or restore the backup) and verify `/api/v1/health`
   before anything else.
4. **Check disk/space and clean shutdown.** Confirm the host has room for the
   upgrade and that the running 0.1.0 instance stops cleanly.

## Upgrade procedure (after explicit go-ahead)

1. Pin the published v0.4.0 image digest in the consumer repository (never a
   fresh database; keep the existing library mount and data volumes).
2. Deploy and watch startup logs for migration completion or any migration
   error. If startup fails, stop and follow the rollback point above; do not
   let a half-started instance write to the database.
3. Verify `/api/v1/health` returns `{"status":"ok"}` and the admin UI loads.
4. Run the verification checklist below on the real library before removing
   the 0.1.0 rollback image/backup.

## Feature verification checklist

Mark each row PASS / FAIL / BLOCKED / UNTESTED with evidence (logs, screenshots,
API responses, issue link) and the tested image digest/commit/hardware.

| Area | Checks | Result | Evidence / notes |
|---|---|---|---|
| Direct play | Direct stream `/stream` range playback, seek, resume | to run | |
| Remux | MKV → fMP4 remux cache path | to run | |
| HLS / VAAPI | HLS ladder on the production hardware (VAAPI), segment play/seek | to run | |
| Concurrent sessions | Multiple concurrent HLS sessions; caps/cleanup | to run | |
| Subtitles (SRT) | SRT sidecar/embedded → WebVTT selection/playback | to run | |
| Subtitles (bitmap) | PGS/DVD burn-in path (and expected 422 when not burnable) | to run | |
| HDR | HDR PQ source handling/tone-map/passthrough | to run | |
| Arabic metadata coverage | Arabic Movies/TV libraries: match rate + localized Arabic metadata fields, unmatched gaps | to run | |
| Markers / trickplay | Intro/credits markers, trickplay generation and serving, markers-status endpoint | to run | |
| Clean shutdown | SIGTERM stops services and reaps children with no orphan ffmpeg | to run | |

## Coverage numbers vs baseline

Re-measure the same definitions as the operator-provided 2026-12-14 baseline
note on the production validation ticket.

| Metric | Operator 0.1.0 baseline (2026-12-14) | v0.4.0 (record after deploy) |
|---|---|---|
| Library items / size | 6,978 items / 4.2 TB (Movies 1,066; Arabic Movies 97; TV Shows 4,988; Arabic TV Shows 827; 3 users) | to record |
| Probe | 6,974 / 6,978 (99.9%) | to record |
| Metadata overall | 6,077 / 6,978 (87.1%) — Movies 99.4%, English TV 94.4%, Arabic TV 25.6% (6 unmatched shows = 576 episodes) | to record |
| Arabic metadata coverage | Match rate above; record localized Arabic title/overview fields present for Arabic libraries | to record |
| Playback mix estimate | ~60% direct play, ~2% remux, ~38% HLS | to record |
| 10-bit / HDR | 1,348 ten-bit items (19.3%); 6 HDR PQ | to record |
| Subtitles | 223 items with tracks; 138 servable (SRT), 85 bitmap-only (PGS/DVD, 422) | to record |
| Markers / trickplay | 366 TV episodes (6.3%) markers; 294 TV episodes (5.1%) trickplay | to record |
| Data gaps | 13 duplicate identity groups, 51 filename-fallback titles, 9 needs-review movies, 44 enrichment failures | to record |
| Runtime | 110 MiB idle RAM, 0.6% CPU, 0 panics in 68k log lines; VAAPI enabled via DB; max 5 HLS sessions | to record |
| Known live bug at baseline | `GET /api/v1/libraries/{id}/markers-status` 500 (`ts.name` → tracked separately) | to record (fixed or still open) |

Definitions:

- **Probe %** — probed items / total items from probe pipeline counters/logs.
- **Metadata %** — items with usable metadata / total items, per library.
- **Arabic metadata coverage** — for each Arabic library: matched metadata rate
  (same metric as baseline) **plus** count/percentage of items with localized
  Arabic title/overview rows present (`metadata_translations`) and the
  unmatched-shows gap.
- **Playback mix** — estimate over the library from probe codec/container
  results using the same formula as the baseline.

## Open gaps

Record every failure, workaround, and untested area here after the run. Do not
mark a row PASS without evidence, and leave untested rows explicitly UNTESTED.

- (none recorded for v0.4.0 yet)
