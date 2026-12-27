---
id: 074
title: "Data lifecycle -- RESTRICT by default, CASCADE exceptions, explicit retention"
status: amended
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-074.sh
---

# ADR-074: Data lifecycle -- RESTRICT by default, CASCADE exceptions, explicit retention

## Rule

- **`ON DELETE RESTRICT` is the default.** A row that owns referenced data
  does not disappear and silently orphan or erase it; deletion is an
  explicit, ordered operation.
- **CASCADE requires registration below.** Only dependents without an
  independent identity or lifetime qualify.
- `downloads.subtitle_track_id` has no FK: the burned-in track is provenance
  for an offline rendition even after track removal or rediscovery.
- **Retention is explicit.** Append-only logs state their window and cap;
  the background prune task enforces them, not the write path. The activity
   feed keeps the newest 10,000 rows or 30 days, whichever is smaller. The
   scheduler's `task_runs` keeps the newest 50 per task, pruned after each run.
- `sessions.device_id` and `devices.merged_into_id` use `ON DELETE SET NULL`
  for historical links. `scheduled_tasks.subject` carries no FK,
  so the library-delete path removes its scan task explicitly
  (`execute_delete_library`).
- **Theme-pointer exception (2026-11-28):** `profiles.theme_id` and
  `theme_state.active_theme_id` name a theme package but carry no foreign key.
  Built-in package ids are embedded in the binary, not rows, so an FK is
  impossible; a deleted upload degrades to the boot resolution fallback
  (user → persona → system default), never a dangling required reference.
  `theme_state` is a singleton (`id = 'active'`).
- **No silent destructive deletes.** Anything that removes user-visible data
  goes through ADR-011's human-confirmation bar.

## Cascade registry

- Membership links depend on both endpoints: `collection_items.collection_id`,
  `collection_items.media_item_id`, `collection_items.show_id`,
  `user_favorites.media_item_id`, `user_favorites.user_id`,
  `user_libraries.library_id`, `user_libraries.user_id`.
- Account-owned data and credentials expire with their owner:
  `devices.user_id`, `profiles.user_id`, `profile_preferences.profile_id`,
  `sessions.user_id`, `share_tokens.created_by`, `webhook_configs.created_by`.
- Downloads and job history depend on their owners or source:
  `downloads.media_item_id`, `downloads.user_id`, `jobs.owner_user_id`,
  `job_runs.job_id`, `task_runs.task_id`.
- Catalog links and translations depend on the linked records:
  `media_item_cast.media_item_id`, `media_item_cast.person_id`,
  `media_item_companies.company_id`, `media_item_companies.media_item_id`,
  `media_item_crew.media_item_id`, `media_item_crew.person_id`,
  `media_item_genres.genre_id`, `media_item_genres.media_item_id`,
  `person_translations.person_id`.
- Derived media and scan records expire with their source:
  `marker_analysis.season_id`, `marker_analysis.show_id`,
  `media_audio_tracks.media_item_id`, `media_markers.derived_from_chapter_id`,
  `media_markers.media_item_id`, `media_probe_state.media_item_id`,
  `media_technical_info.media_item_id`, `scan_collisions.library_id`,
  `scan_collisions.winner_item_id`, `show_provider_episode_gaps.show_id`,
  `subtitles.media_item_id`, `trickplay_data.media_item_id`.
- Playback history and sync authority belong to the viewer/item pair:
  `playback_state.user_id`, `playback_state.media_item_id`,
  `playback_sync.user_id`, `playback_sync.media_item_id`. Monthly duration
  credits have no identity outside that history: `playback_watch_months.playback_id`
  cascades when deletion of either parent removes the playback row.

## Enforcement

- `scripts/adr/guards/adr-074.sh` checks that the cascade registry, allowlist
  and migration declarations agree in both directions.

## Amendments

- 2026-12-28 — ADR-110 supersedes the December 26 reset policy. Reset clears
  current progress and completion only. It preserves lifetime play count and
  monthly credits, advances the revision fence and records at most one retry
  receipt so delayed offline writes stay stale. Reset is not parent deletion.

- 2026-10-30 — named exceptions for the on-demand queue:
  `jobs.owner_user_id` and `job_runs.job_id` cascade with their owner (a one-off
  job and its attempts have no identity without it). `job_runs` is capped at 50
  per job, and terminal jobs are pruned after 7 days by the queue's hourly
  retention pass.
