# Admin Panel

The admin dashboard (`/admin/*`) turns every admin destination into a real,
server-backed screen. It was built in six phases (foundation, config
management, feature backends, wire-up, new pages, cleanup) — plan at
`docs/plans/archive/admin-panel.md`.

## What the admin gets

| Page | Data source | Controls |
|---|---|---|
| Overview | `GET /system/info`, `GET /system/storage`, `GET /activity-feed` | live uptime, stat tiles (libraries / media items / TV shows / movies · users / active sessions / missing metadata / needs review), storage by media type, recent activity (human-readable event labels) |
| Users + user detail | `GET /users`, `GET /users/{id}/stats`, `GET /sessions` | create/edit/delete users, library access (admin accounts always see all libraries), watch stats |
| Libraries | `GET /libraries`, `GET /libraries/detect-folders?path=` | add/edit/delete (modal form), detect-folders follows the typed path, per-library schedule |
| Scan | `GET /libraries/{id}/trickplay-status`, scan-schedules | scan start/cancel, per-library schedule, manual trickplay generate ("generate thumbnails now") |
| Scheduled tasks | `GET/POST/PATCH/DELETE /admin/scheduled-tasks`, `GET /admin/job-kinds` | every background task (scans, cache cleanup, maintenance) with a typed schedule editor, enable/disable, run-now, and run history |
| Storage | `GET /system/storage`, `GET /admin/downloads` | per-library bytes, caches (capitalised + tooltips), data-dir gauge, per-row download delete |
| Backups | `/backups` CRUD | create, download, delete, restore (applied on next restart); readable file names (`SERVER_DATE_TIME_mariner_backup.db`) + creator username |
| Duplicates | `GET /admin/duplicates`, `POST /admin/duplicates/resolve`, `GET /admin/duplicates/resolved`, `POST /admin/duplicates/undo` | identity-first groups; one Resolve action — acknowledge (keep all) or remove selected members (file stays on disk) — persisted so the group never returns; subtle undo list |
| Devices | `GET /devices`, `POST /devices/{id}/revoke` | one row per device (browser/app installation), labelled from the User-Agent, grouped by user with a device-level sign-out that removes the device |
| Health | `GET /admin/health`, `GET /admin/metadata/providers`, `POST /admin/metadata/{id}/search`, `POST /admin/metadata/{id}/apply` | needs-review + missing-files buckets, missing-metadata buckets (media items / seasons / shows), manual metadata resolve modal (pick provider → search or provider id → apply) |
| Requests | `GET /admin/requests`, `POST /admin/requests/{id}/resolve` | the user request inbox (provider snapshots + manual fallbacks), pending badge, requester identity, and mark added/exists/declined actions |
| Share links | `GET/POST /share-tokens`, `DELETE /share-tokens/{token}` (revoke), `DELETE /share-tokens/{token}/purge` (delete) | create share links (guest UI page `/share/{token}`), revoke (keeps row) or delete (removes row) |
| Webhooks | `/webhooks` CRUD | create/delete, per-webhook test delivery; event names render human-readable |
| Settings | `GET/PUT/DELETE /settings/{key}`, `DELETE /sessions` | card grid with editable registry + value source, search, read-only server rows with tooltips, late "restart required" badges (shown only after saving that option), "End all other sessions" |
| Import / Sync / Bandwidth / Power | — | honest `ComingSoonPanel` (MAR-061 / MAR-047) — roadmap opens in a modal |

## Settings subsystem (config management)

A registry (`crates/core/src/config/`, `EDITABLE_SETTINGS`) defines every
admin-editable setting: key, `SettingKind` (String/Bool/U64/U32/U8/Usize/
LogLevel/LogFormat), its env var, whether it is **hot** (applies instantly via
an injection point) or restart-required, and its settings card. `validate_setting`
is the single validation site (type + range, e.g. `trickplay.jpeg_quality` 2–31,
`activity_feed.retention_days` 1–365). The registry currently has 35 entries —
besides the originals it covers the trickplay geometry knobs (hot per generation
job), the HLS cache TTL, OIDC auto-provisioning, the enrichment pipeline
concurrency/timeouts, and the unified `[hardware]` acceleration block — four
keys: `hardware.encoding.enabled`/`device` and `hardware.decoding.enabled`/
`device`, all restart-required — the mechanisms are resolved and probed once
at startup).

`ConfigStore` (`crates/core/src/config/store.rs`) layers values: default →
file → env → **DB** (the `app_settings` table is the top layer, so the admin UI
shows and controls the effective value — provenance is always visible).
`SettingsService` applies hot values at their injection points (`main.rs`:
log-level tracing reload, session expiry, downloads TTL, activity-feed
retention, trickplay `jpeg_quality`/`enabled`, `server.name`).

Registry (current):

| Key | Kind | Hot | Section |
|---|---|---|---|
| `server.name` | String | yes | General |
| `auth.session_expiry_hours` | U64 | yes | Session |
| `log_level` | LogLevel | yes | Logging |
| `logging.format` | LogFormat | no | Logging |
| `activity_feed.retention_days` | U32 | yes | Events |
| `activity_feed.max_rows` | U32 | yes | Events |
| `downloads.ttl_seconds` | U64 | yes | Downloads |
| `trickplay.enabled` | Bool | yes | Playback |
| `trickplay.jpeg_quality` | U8 | yes | Playback |
| `trickplay.max_concurrent` | Usize | no | Playback |
| `hardware.encoding.enabled` | Bool | no | Hardware |
| `hardware.encoding.device` | String | no | Hardware |
| `hardware.decoding.enabled` | Bool | no | Hardware |
| `hardware.decoding.device` | String | no | Hardware |
| `enrichment.metadata_language` | String | no | Playback |
| `enrichment.probe_enabled` | Bool | no | Playback |

API: `GET /settings` lists every entry with `source`
(`default`/`file`/`env`/`db`) and `restart_required`; `PUT /settings/{key}`
with `{value: any}` returns `SettingAppliedResponse {key, value, source,
restart_required, applied}`; `DELETE /settings/{key}` resets to the default
(idempotent). Unknown key or invalid value → 422.

The settings cards run in a logical UX order (Server → Session → Sign-in →
Hardware → Playback → Streaming → Enrichment → Downloads → Images → Logging →
Events). The Hardware card owns every accelerated operation: separate
encoding and decoding toggles, each with a driver dropdown listing the GPUs
Mariner detects by name and availability (from the `hardware.devices`
read-only setting; the device index is resolved automatically). A single
"Restart required" badge appears in
a card's footer, next to "All changes are saved", only after you save one of
that card's restart-required options — fields themselves never show it.

## New backend features

- **Backups (`crates/core/src/services/ops/backup.rs` + `models/backup.rs`).**
  SQLite online backup via the rusqlite backup API (no `VACUUM INTO`).
  `database.backups_dir` (default `./data/backups`, auto-created).
  Restore writes a `restore.pending` marker; `apply_pending_restore` swaps
  the DB on the next boot — failure keeps the existing DB and logs loudly.
  Backup download is a ranged file serve (`routes/serve.rs`).
- **Duplicates (`services/ops/duplicates.rs`, ADR-084).** Identity-first:
  items sharing a real `(provider, provider_id)` group first (same title, any
  encode), then unenriched items by `(size, duration_seconds)`; capped at
  100 groups / 20 items. The single Resolve action is persisted in
  `duplicate_resolutions` (keyed by the group's canonical `group_key`) so a
  reviewed group never returns — `acknowledge` keeps everything, `remove`
  deletes the selected members' DB rows and caches (the media file stays on
  disk and a rescan re-imports it). A subtle Resolved list supports undo.
- **Media health.** Missing files + `needs_review` items (each capped at
  50) plus per-library pipeline status; `summary` is `ok` when both buckets
  are empty.
- **Scheduled tasks (`models/scheduled_task/` + `services/ops/scheduler/`,
  ADR-079).** One generic store runs every periodic task — scans
  (`kind="scan"`, subject = library id, interval ≥ 15 min), image
  maintenance, activity prune, expired-session cleanup, database maintenance,
  download/HLS/remux cleanup, and subtitle pre-extraction. The engine
  (`scheduler/engine.rs`) ticks every 60 s, single-flights, and backs off
  failing tasks; each job is a declarative `Job` value (metadata + handler) and
  every built-in lives in `scheduler/builtins.rs` — the single registration
  point (a new job is a factory + one line in `builtin_jobs`). `GET/POST/PATCH/
  DELETE /admin/scheduled-tasks`, `POST …/{id}/run`, `GET /admin/job-kinds`. The
  per-library schedule API (`GET /scan-schedules`,
  `GET/PUT/DELETE /libraries/{id}/schedule`) is a thin view over `kind="scan"`
  tasks.
- **Watch stats.** `GET /users/{id}/stats` returns lifetime totals (watched
  time, completed titles) plus in-progress count, a per-library breakdown, the
  six most-watched titles, and zero-padded monthly buckets (last 6 months), all
  from `completed = 1` playback rows. `GET /me/stats` keeps the light totals +
  monthly shape for the self-service `ActivityCard`.
- **Webhook test.** `POST /webhooks/{id}/test` performs a live delivery;
  success → 200 `{delivered: true}`, failure → 502 with the reason.
  No retries, no bus publish.
- **Trickplay toggle.** `PUT /libraries/{id}` gained the optional
  `trickplay_enabled` field (existing update bodies still parse).

## New events

`settings.updated`, `session.revoked`, `backup.created`,
`backup.restored`, `scan_schedule.updated`, `media_request.created`,
`media_request.resolved`, `media_request.withdrawn` (see
`crates/core/src/events/mod.rs` for the exact `EVENT_NAME` constants) —
published on the same EventBus as the existing scan/enrichment/stream events.
The request events deliberately carry only ids/status, never request content.

## Frontend conventions

Admin pages consume `hooks/use-*.ts` against the generated openapi-fetch
`client` (TanStack Query, keys in `lib/query-keys.ts`); no `lib/mock`
`initialData` remains anywhere under `pages/admin/**` or the admin hooks.
Every page has skeleton → data → empty → error states (ADR-047) and
`ComingSoonPanel` on the placeholder tabs. Tests mock the client via
`test/mocks/client.ts` (`createClientMockShape` + `apiOk`).

Admin navigation lives in the desktop rail: on `/admin` routes `ShellRail`
swaps the primary nav for the grouped `AdminSidebarNav` (Management / Content
/ Access & notifications / System) with a "Back to home" exit link; the pill
bar (`AdminNav`) is the mobile-only fallback. Both surfaces share one item
list (`components/admin/admin-nav.ts`).

Loading states are skeleton-only: `PageSkeleton` (`components/ui/`) takes a
`shape` prop (table/cards/list/form/settings/dashboard) that mimics each
page's content. Admin routes are eagerly imported, so there is no Suspense
fallback phase — each page's shaped `PageSkeleton` is the single loading
state (no spinners, no generic-then-shaped double layer).
