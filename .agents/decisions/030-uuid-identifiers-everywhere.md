---
id: 030
title: "UUID identifiers everywhere"
status: amended
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-030.sh
---

# ADR-030: UUID identifiers everywhere

## Rule

1. Apps generate **UUID v7** entity ids stored as `TEXT PRIMARY KEY`.
   SQLite never mints ids; `INTEGER PRIMARY KEY AUTOINCREMENT` is banned.
2. Bearers use **UUID v4** (`Uuid::new_v4()`). Sole exception (2026-12-29):
   a cold download derives its transfer bearer from the v4 readiness token
   and a registry secret for repeatable redemption (see `docs/architecture.md`).
3. Ids are **domain newtypes** from `crates/types/src/domain.rs`, generated
   with `id_type!` and `XxxId::new()`. The inner `String` is private;
   construction goes through `new()` or validated `parse_str()` / `FromStr`.
4. `parse_str()` validates and canonicalizes to hyphenated lowercase UUID.
   Handlers use `Path(id): Path<String>` + `XxxId::parse_str(&id)?` so
   malformed ids are 422, not a misleading 404.
5. DTO id fields serialize as strings. Newtypes are non-`Copy` (they wrap
   `String`); reuse via `.clone()` or references.
6. `ORDER BY <id>` is creation order (v7 timestamp + counter). Do not
   reintroduce numeric-ordering assumptions; order by a real timestamp/name
   when ordering matters.
7. New tables follow rule 1. Ids in cache paths (trickplay, subtitles,
   downloads) are the UUID strings stored in the DB.

## Sanctioned composite / natural-key exceptions

The ordered composite-key registry below is read by the guard. Use the
`events.` prefix for sidecar tables. Each row represents state owned by
its parent pair, a keyed metadata fact, or a scanner observation; none
has a separate entity identity.

```composite-keys
alternate_titles(entity_type,entity_id,source,language,normalized_title)
marker_analysis(show_id,season_id)
metadata_refresh_state(entity_type,entity_id)
metadata_translations(entity_type,entity_id,language,field)
person_translations(person_id,language,field)
playback_sync(user_id,media_item_id)
playback_watch_months(playback_id,month)
profile_preferences(profile_id,key)
scan_collisions(library_id,loser_path)
search_index_rows(entity_type,entity_id)
show_provider_episode_gaps(show_id,season_number,episode_number)
user_libraries(user_id,library_id)
```

- `share_tokens` — token is the primary key (bearer credential).
- `user_libraries` — composite `(user_id, library_id)`.
- `profile_preferences` — composite `(profile_id, key)`.
- `app_settings` — key is the primary key (runtime config table).
- `marker_analysis` — composite `(show_id, season_id)`; the row *is* the
  analysis state, one per pair.
- `search_index_rows` — internal `(entity_type, entity_id) → doc_rowid` map;
  never exposed, deleted by rowid on FTS sync.
- `sessions` — opaque v7 `id` primary key so the admin device list can revoke
  by id; the bearer token is a UNIQUE v4 column.
- `themes` — the slug `id` is the external package identity
  (`mariner-dark`, `kid`, …), like `app_settings`; never a bearer token and
  never filesystem-derived.
- `theme_state` and `installation_state` — singleton records keyed by
  `id = 'active'` and `id = 'server'`, respectively.

## Enforcement

- `scripts/adr/guards/adr-030.sh` — no autoincrement, TEXT PKs, exact
  composite key registration, v7 entity ids, v4 tokens, newtypes only.

## Amendments

- 2026-12-28 — `playback_watch_months` uses `(playback_id, month)` WITHOUT
  ROWID. A UTC duration bucket has no independent identity (ADR-110).
- 2026-12-26 — `playback_sync` uses the composite UUID primary key
  `(user_id, media_item_id)` WITHOUT ROWID. A revision fence has no independent
  identity. Its optional last mutation UUID identifies a retry, not an entity.

- 2026-09-02 — `marker_analysis` composite-PK exception.
- 2026-10-03 — the newtype count changed (38); the rule is unchanged.
- 2026-10-04 — newtypes moved to `mariner-types`.
- 2026-10-09 — `search_index_rows` composite-PK exception.
- 2026-11-28 — `themes`/`theme_state` natural-key exceptions.
