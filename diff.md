diff --git a/crates/api/src/lib.rs b/crates/api/src/lib.rs
index f5a6243..89e1d92 100644
--- a/crates/api/src/lib.rs
+++ b/crates/api/src/lib.rs
@@ -418,6 +418,7 @@ impl AppState {
                 pool.clone(),
                 mariner_core::scanner::ScannerService::with_event_bus(pool.clone(), events.clone()),
                 events.clone(),
+                None,
             ),
             trickplay_service: None,
             trickplay_pool: None,
diff --git a/crates/core/src/scanner/orchestrator.rs b/crates/core/src/scanner/orchestrator.rs
index b94378a..cb13480 100644
--- a/crates/core/src/scanner/orchestrator.rs
+++ b/crates/core/src/scanner/orchestrator.rs
@@ -14,10 +14,15 @@ use crate::events::{EventBus, ScanCompleted, ScanStarted, ScanWalkProgress};
 use crate::models::library;
 use crate::models::media_item;
 use crate::models::tv_show;
-use crate::models::{LibraryType, NewLibrary, ScanStatus};
+use crate::models::{LibraryType, NewLibrary};
+
+// Re-imported for tests below.
+#[allow(unused_imports)]
+use crate::models::ScanStatus;
 use crate::scanner::{ScanError, ScannerService};
 use crate::services::{EnrichmentTask, EnrichmentWorkerPool};
 use crate::services::{ProbeTask, ProbeWorkerPool};
+use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
 use futures_util::FutureExt;
 use sqlx::SqlitePool;
 use std::collections::HashMap;
@@ -115,13 +120,19 @@ pub struct ScanOrchestratorService {
     probe_pool: Option<ProbeWorkerPool>,
     events: EventBus,
     registry: ScanRegistry,
+    write_actor: Option<WriteActorHandle>,
 }
 
 impl ScanOrchestratorService {
     /// Create the orchestrator. `events` must be the fully-populated bus (all
     /// subscribers registered) so pipeline events reach SSE/webhook/feed.
     /// Pools are attached via the builder methods below.
-    pub fn new(pool: SqlitePool, scanner: ScannerService, events: EventBus) -> Self {
+    pub fn new(
+        pool: SqlitePool,
+        scanner: ScannerService,
+        events: EventBus,
+        write_actor: Option<WriteActorHandle>,
+    ) -> Self {
         Self {
             pool,
             scanner,
@@ -129,6 +140,7 @@ impl ScanOrchestratorService {
             probe_pool: None,
             events,
             registry: ScanRegistry::default(),
+            write_actor,
         }
     }
 
@@ -191,11 +203,19 @@ impl ScanOrchestratorService {
                     );
                     // The scan_status may still be 'scanning' in the DB; reset
                     // it so the library isn't permanently stuck.
-                    if let Err(e) =
-                        library::set_scan_status(&this.pool, cleanup_id.clone(), ScanStatus::Idle)
-                            .await
-                    {
-                        tracing::error!(library_id = %cleanup_id, error = %e, "failed to reset scan_status after panic");
+                    if let Some(ref wa) = this.write_actor {
+                        let (tx, rx) = tokio::sync::oneshot::channel();
+                        let _ = wa.send_low(WriteCommand::GenericUpdate {
+                            table: TableName::Libraries,
+                            set_columns: vec!["scan_status"],
+                            set_values: vec![SqlValue::text("idle")],
+                            filter_columns: vec!["id"],
+                            filter_values: vec![SqlValue::text(cleanup_id.as_str())],
+                            reply: tx,
+                        });
+                        if let Ok(Err(e)) = rx.await {
+                            tracing::error!(library_id = %cleanup_id, error = %e, "failed to reset scan_status after panic");
+                        }
                     }
                 }
             }
@@ -209,6 +229,69 @@ impl ScanOrchestratorService {
         self.registry.request_cancel(library_id)
     }
 
+    /// Set the scan_status column on a library via the WriteActor.
+    /// Fire-and-forget: logs errors but does not propagate them.
+    async fn write_scan_status(&self, library_id: &LibraryId, status: &str) {
+        let wa = match &self.write_actor {
+            Some(wa) => wa,
+            None => {
+                tracing::warn!(library_id = %library_id, "no WriteActor — scan_status write skipped");
+                return;
+            }
+        };
+        let (tx, rx) = tokio::sync::oneshot::channel();
+        if wa
+            .send_low(WriteCommand::GenericUpdate {
+                table: TableName::Libraries,
+                set_columns: vec!["scan_status"],
+                set_values: vec![SqlValue::text(status)],
+                filter_columns: vec!["id"],
+                filter_values: vec![SqlValue::text(library_id.as_str())],
+                reply: tx,
+            })
+            .is_err()
+        {
+            tracing::error!(library_id = %library_id, "write_actor not running — scan_status not updated");
+            return;
+        }
+        if let Ok(Err(e)) = rx.await {
+            tracing::error!(library_id = %library_id, status = %status, error = %e, "scan_status update failed");
+        }
+    }
+
+    /// Record scan completion in the libraries row via the WriteActor.
+    async fn write_scan_completed(&self, library_id: &LibraryId, now: i64) {
+        let wa = match &self.write_actor {
+            Some(wa) => wa,
+            None => {
+                tracing::warn!(library_id = %library_id, "no WriteActor — scan_completed write skipped");
+                return;
+            }
+        };
+        let (tx, rx) = tokio::sync::oneshot::channel();
+        if wa
+            .send_low(WriteCommand::GenericUpdate {
+                table: TableName::Libraries,
+                set_columns: vec!["last_scan_at", "scan_status", "updated_at"],
+                set_values: vec![
+                    SqlValue::integer(now),
+                    SqlValue::text("idle"),
+                    SqlValue::integer(now),
+                ],
+                filter_columns: vec!["id"],
+                filter_values: vec![SqlValue::text(library_id.as_str())],
+                reply: tx,
+            })
+            .is_err()
+        {
+            tracing::error!(library_id = %library_id, "write_actor not running — scan_completed not recorded");
+            return;
+        }
+        if let Ok(Err(e)) = rx.await {
+            tracing::error!(library_id = %library_id, error = %e, "record_scan_completed failed");
+        }
+    }
+
     /// Run the full pipeline synchronously — used by tests and internally by
     /// [`start`](Self::start). Publishes `ScanStarted` / `ScanWalkProgress` /
     /// `ScanCompleted`, persists `scan_status` and `last_scan_at`.
@@ -227,7 +310,7 @@ impl ScanOrchestratorService {
             return Err(ScanOrchestratorError::PathUnset);
         }
 
-        library::set_scan_status(&self.pool, library_id.clone(), ScanStatus::Scanning).await?;
+        self.write_scan_status(&library_id, "scanning").await;
         self.events
             .publish(&ScanStarted {
                 library_id: library_id.clone(),
@@ -259,7 +342,7 @@ impl ScanOrchestratorService {
         let scan = match scan_result {
             Ok(report) => report,
             Err(e) => {
-                library::set_scan_status(&self.pool, library_id.clone(), ScanStatus::Idle).await?;
+                self.write_scan_status(&library_id, "idle").await;
                 return Err(e.into());
             }
         };
@@ -344,16 +427,7 @@ impl ScanOrchestratorService {
         }
 
         let finished = crate::util::now_secs()?;
-        if let Err(e) =
-            library::record_scan_completed(&self.pool, library_id.clone(), finished).await
-        {
-            tracing::error!(%library_id, error = %e, "record_scan_completed failed — resetting scan_status to idle");
-            if let Err(reset_err) =
-                library::set_scan_status(&self.pool, library_id.clone(), ScanStatus::Idle).await
-            {
-                tracing::error!(%library_id, error = %reset_err, "failed to reset scan_status after completion write error");
-            }
-        }
+        self.write_scan_completed(&library_id, finished).await;
 
         self.events
             .publish(&ScanCompleted {
@@ -413,20 +487,75 @@ impl ScanOrchestratorService {
                         created_at: now,
                         updated_at: now,
                     };
-                    let lib = match library::insert(&self.pool, &new_lib).await {
-                        Ok(lib) => lib,
-                        // A config path whose basename collides with an existing
-                        // library name (e.g. two folders both named "movies")
-                        // must not abort the whole import — warn and move on so
-                        // the remaining paths still register this boot.
-                        Err(crate::models::ModelError::DuplicateLibrary(_)) => {
-                            tracing::warn!(
-                                path = %new_lib.path,
-                                "skipping configured library path — a library with this name already exists"
-                            );
-                            continue;
+                    let lib_id = crate::domain::LibraryId::new();
+                    let lib = if let Some(wa) = &self.write_actor {
+                        let (tx, rx) = tokio::sync::oneshot::channel();
+                        if wa
+                            .send_low(WriteCommand::GenericInsert {
+                                table: TableName::Libraries,
+                                columns: vec![
+                                    "id",
+                                    "name",
+                                    "type",
+                                    "path",
+                                    "trickplay_enabled",
+                                    "scan_status",
+                                    "created_at",
+                                    "updated_at",
+                                ],
+                                values: vec![
+                                    SqlValue::text(lib_id.as_str()),
+                                    SqlValue::text(&new_lib.name),
+                                    SqlValue::text(new_lib.r#type.as_str()),
+                                    SqlValue::text(&new_lib.path),
+                                    SqlValue::integer(1),
+                                    SqlValue::text("idle"),
+                                    SqlValue::integer(now),
+                                    SqlValue::integer(now),
+                                ],
+                                reply: tx,
+                            })
+                            .is_err()
+                        {
+                            return Err(crate::models::ModelError::DatabaseError(
+                                "write_actor not running".to_owned(),
+                            )
+                            .into());
+                        }
+                        match rx.await {
+                            Ok(Ok(_)) => library::find_by_id(&self.pool, lib_id).await?,
+                            Ok(Err(e)) => {
+                                if format!("{e}").contains("UNIQUE") {
+                                    tracing::warn!(
+                                        path = %new_lib.path,
+                                        "skipping configured library path — a library with this name already exists"
+                                    );
+                                    continue;
+                                }
+                                return Err(crate::models::ModelError::DatabaseError(
+                                    e.to_string(),
+                                )
+                                .into());
+                            }
+                            Err(_) => {
+                                return Err(crate::models::ModelError::DatabaseError(
+                                    "write_actor channel closed".to_owned(),
+                                )
+                                .into());
+                            }
+                        }
+                    } else {
+                        match library::insert(&self.pool, &new_lib).await {
+                            Ok(lib) => lib,
+                            Err(crate::models::ModelError::DuplicateLibrary(_)) => {
+                                tracing::warn!(
+                                    path = %new_lib.path,
+                                    "skipping configured library path — a library with this name already exists"
+                                );
+                                continue;
+                            }
+                            Err(e) => return Err(e.into()),
                         }
-                        Err(e) => return Err(e.into()),
                     };
                     report.created += 1;
                     if r#type == crate::models::LibraryType::Other {
@@ -498,23 +627,28 @@ mod tests {
         (created.library, dir)
     }
 
-    fn orchestrator(pool: &SqlitePool, bus: EventBus) -> ScanOrchestratorService {
+    async fn orchestrator(
+        pool: &SqlitePool,
+        write_actor: WriteActorHandle,
+        bus: EventBus,
+    ) -> ScanOrchestratorService {
         ScanOrchestratorService::new(
             pool.clone(),
             ScannerService::with_event_bus(pool.clone(), bus.clone()),
             bus,
+            Some(write_actor),
         )
     }
 
     #[tokio::test]
     async fn pipeline_inserts_items_and_publishes_events() {
-        let pool = test_support::test_pool().await;
-        let (lib, _dir) = library_with_file(&pool).await;
+        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
+        let (lib, _media_dir) = library_with_file(&pool).await;
 
         let mut bus = EventBus::new();
         let seen = Arc::new(Mutex::new(Vec::new()));
         bus.subscribe(CapturingSubscriber { seen: seen.clone() });
-        let orchestrator = orchestrator(&pool, bus);
+        let orchestrator = orchestrator(&pool, handle, bus).await;
 
         orchestrator
             .run_pipeline(lib.id.clone(), Arc::new(AtomicBool::new(false)))
@@ -540,7 +674,7 @@ mod tests {
 
     #[tokio::test]
     async fn pipeline_fires_walk_progress_for_many_files() {
-        let pool = test_support::test_pool().await;
+        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
         let dir = TempDir::new().expect("temp dir");
         // 205 matching files → progress fires at 100 and 200.
         for i in 0..205 {
@@ -558,7 +692,7 @@ mod tests {
         let mut bus = EventBus::new();
         let seen = Arc::new(Mutex::new(Vec::new()));
         bus.subscribe(CapturingSubscriber { seen: seen.clone() });
-        let orchestrator = orchestrator(&pool, bus);
+        let orchestrator = orchestrator(&pool, handle.clone(), bus).await;
 
         orchestrator
             .run_pipeline(created.library.id.clone(), Arc::new(AtomicBool::new(false)))
@@ -576,9 +710,9 @@ mod tests {
 
     #[tokio::test]
     async fn start_rejects_already_running_scan() {
-        let pool = test_support::test_pool().await;
-        let (lib, _dir) = library_with_file(&pool).await;
-        let orchestrator = orchestrator(&pool, EventBus::new());
+        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
+        let (lib, _media_dir) = library_with_file(&pool).await;
+        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;
 
         // Hold a registry entry to simulate an in-flight scan deterministically
         // (a real background scan could finish before the second call).
@@ -594,8 +728,8 @@ mod tests {
 
     #[tokio::test]
     async fn start_rejects_missing_library_and_unset_path() {
-        let pool = test_support::test_pool().await;
-        let orchestrator = orchestrator(&pool, EventBus::new());
+        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
+        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;
 
         let err = orchestrator
             .start(LibraryId::new())
@@ -614,9 +748,9 @@ mod tests {
 
     #[tokio::test]
     async fn cancel_requires_a_running_scan() {
-        let pool = test_support::test_pool().await;
-        let (lib, _dir) = library_with_file(&pool).await;
-        let orchestrator = orchestrator(&pool, EventBus::new());
+        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
+        let (lib, _media_dir) = library_with_file(&pool).await;
+        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;
 
         let err = orchestrator.cancel(&lib.id).expect_err("nothing running");
         assert!(matches!(err, ScanOrchestratorError::NotScanning));
@@ -624,14 +758,14 @@ mod tests {
 
     #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
     async fn import_config_paths_creates_and_scans_once() {
-        let (pool, _db_dir) = test_support::test_pool_file().await;
+        let (pool, handle, _db_dir) = test_support::test_pool_with_actor().await;
         let dir = TempDir::new().expect("temp dir");
         // The type heuristic reads the folder name — a random temp dir name
         // would guess "other" and scan nothing, so use a hinting subfolder.
         let movies = dir.path().join("Movies");
         fs::create_dir(&movies).expect("create Movies");
         fs::write(movies.join("movie.mkv"), b"x").expect("write");
-        let orchestrator = orchestrator(&pool, EventBus::new());
+        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;
 
         let first = orchestrator
             .import_config_paths(&[movies])
@@ -668,11 +802,11 @@ mod tests {
 
     #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
     async fn import_config_paths_normalizes_trailing_slashes() {
-        let (pool, _db_dir) = test_support::test_pool_file().await;
+        let (pool, handle, _db_dir) = test_support::test_pool_with_actor().await;
         let dir = TempDir::new().expect("temp dir");
         let movies = dir.path().join("Movies");
         fs::create_dir(&movies).expect("create Movies");
-        let orchestrator = orchestrator(&pool, EventBus::new());
+        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;
 
         // First boot with a trailing slash — must create the row (and scan it).
         let mut with_slash = movies.as_os_str().to_os_string();
@@ -697,12 +831,12 @@ mod tests {
 
     #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
     async fn import_config_paths_name_collision_skips_and_continues() {
-        let (pool, _db_dir) = test_support::test_pool_file().await;
+        let (pool, handle, _db_dir) = test_support::test_pool_with_actor().await;
         let dir = TempDir::new().expect("temp dir");
         let movies_a = dir.path().join("Movies");
         let movies_b = dir.path().join("nested").join("Movies");
         fs::create_dir_all(&movies_b).expect("create nested Movies");
-        let orchestrator = orchestrator(&pool, EventBus::new());
+        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;
 
         let first = orchestrator
             .import_config_paths(std::slice::from_ref(&movies_a))
@@ -792,6 +926,7 @@ mod tests {
             pool.clone(),
             ScannerService::with_event_bus(pool.clone(), bus.clone()),
             bus,
+            Some(handle),
         )
         .with_enrichment_pool(enrichment_pool);
 
diff --git a/crates/core/src/services/enrichment.rs b/crates/core/src/services/enrichment.rs
index f007702..4a28cac 100644
--- a/crates/core/src/services/enrichment.rs
+++ b/crates/core/src/services/enrichment.rs
@@ -8,23 +8,27 @@
 //! This is the central use case of MAR-024, wired as a distinct operation
 //! (not auto-chained to scanning per the task's design decision).
 
-use crate::domain::{GenreId, ItemId, LibraryId, PersonId, ShowId};
+use crate::domain::{ItemId, LibraryId, ShowId};
 use crate::events::{BulkEnrichmentProgress, EventBus, ItemMetadataUpdated};
 use crate::filename_parser::{self, ParsedFilename};
 use crate::metadata::gateway::Gateway;
 use crate::metadata::{GatewayError, NfoError, ProviderError, ProviderMetadata};
-use crate::models::genre::{self, NewGenre, NewMediaItemGenre};
-use crate::models::media_item::{self, LinkToAlbumParams, LinkToSeasonParams, MediaItem};
-use crate::models::media_metadata::{self, UpsertMetadata};
-use crate::models::person::{self, NewMediaItemCast, NewMediaItemCrew, NewPerson};
-#[allow(unused_imports)]
-use crate::models::{self, album, artist, tv_season, tv_show, LibraryType, ModelError};
+use crate::models::media_item::{self, MediaItem};
+use crate::models::media_metadata;
+#[cfg(test)]
+use crate::models::media_metadata::UpsertMetadata;
+#[cfg(test)]
+use crate::models::{genre, person};
+use crate::models::{tv_season, tv_show, LibraryType, ModelError};
+// Tests reference items via `models::Foo`.
+#[cfg(test)]
+use crate::models;
 use crate::parental::ContentRestriction;
 use crate::services::parental::assert_item_viewable;
 use crate::write_actor::{WriteActorHandle, WriteCommand};
 use futures_util::FutureExt;
 use sqlx::SqlitePool;
-use std::collections::{HashMap, HashSet};
+use std::collections::HashMap;
 use std::path::Path;
 use std::str::FromStr;
 use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
@@ -886,59 +890,7 @@ impl EnrichmentService {
         self.search_and_fetch(parsed, library_type).await
     }
 
-    /// Write metadata inside a transaction.
-    #[allow(dead_code)]
-    async fn write_metadata_in_tx(
-        &self,
-        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
-        item_id: ItemId,
-        metadata: &ProviderMetadata,
-        needs_review: bool,
-    ) -> Result<(), EnrichmentError> {
-        media_metadata::upsert_from_provider(
-            &mut **tx,
-            UpsertMetadata {
-                media_item_id: item_id,
-                metadata,
-                needs_review,
-            },
-        )
-        .await?;
-        Ok(())
-    }
-
-    /// Write linked tables inside a transaction.
-    #[allow(dead_code)]
-    async fn write_linked_tables_in_tx(
-        &self,
-        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
-        item_id: ItemId,
-        library_id: LibraryId,
-        metadata: &ProviderMetadata,
-        parsed: &ParsedFilename,
-        library_type: &LibraryType,
-    ) -> Result<(), EnrichmentError> {
-        match library_type {
-            LibraryType::Tv => {
-                self.write_tv_linkage_in_tx(tx, item_id.clone(), library_id, metadata, parsed)
-                    .await?;
-            }
-            LibraryType::Music => {
-                self.write_music_linkage_in_tx(tx, item_id.clone(), metadata, parsed)
-                    .await?;
-            }
-            _ => {}
-        }
-
-        self.write_genres_in_tx(tx, item_id.clone(), &metadata.genres)
-            .await?;
-        self.write_cast_in_tx(tx, item_id.clone(), &metadata.cast)
-            .await?;
-        self.write_crew_in_tx(tx, item_id, &metadata.crew).await?;
-
-        Ok(())
-    }
-
+    // ---- write helpers ----
     /// Find items in a library that need enrichment (no metadata, or
     /// metadata flagged `needs_review`). Uses a LEFT JOIN in SQL to avoid
     /// loading every item into memory for filtering.
@@ -963,423 +915,12 @@ impl EnrichmentService {
             .map_err(EnrichmentError::Gateway)
     }
 
-    // ---- write helpers (all inside transaction) ----
-
-    #[allow(dead_code)]
-    async fn write_tv_linkage_in_tx(
-        &self,
-        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
-        item_id: ItemId,
-        library_id: LibraryId,
-        // Passed for signature compatibility; show metadata is now handled
-        // by `enrich_show` (Phase 5) — episode provider IDs no longer leak
-        // into the show record.
-        _metadata: &ProviderMetadata,
-        parsed: &ParsedFilename,
-    ) -> Result<(), EnrichmentError> {
-        let show_name = crate::services::enrichment::normalize_name(&parsed.title);
-
-        // Scanner already created the show scaffold — just look it up.
-        // Fallback: create if somehow missing (shouldn't happen).
-        let show =
-            match tv_show::find_by_title_and_library(&mut **tx, &show_name, library_id.clone())
-                .await?
-            {
-                Some(s) => s,
-                None => {
-                    let now = crate::util::now_secs()?;
-                    tv_show::insert(
-                        &mut **tx,
-                        &tv_show::NewTvShow {
-                            library_id,
-                            title: parsed.title.clone(),
-                            provider_id: None,
-                            provider: None,
-                            created_at: now,
-                            updated_at: now,
-                        },
-                    )
-                    .await?
-                }
-            };
-
-        // Link episode to season. The scanner already created the season scaffold
-        // and set season_id on new items. For items scanned before Phase 1, this
-        // is the first time they get linked — scanner-created items already have
-        // the link and this is a no-op update.
-        if let Some(season_number) = parsed.season {
-            // Try to find the scanner-created season first.
-            let season = match tv_season::find_by_show_id_and_season_number(
-                &mut **tx,
-                show.id.clone(),
-                season_number,
-            )
-            .await?
-            {
-                Some(s) => s,
-                None => {
-                    // Scanner didn't create this season (shouldn't happen, but
-                    // handle gracefully — e.g. multi-episode file, or the
-                    // filename parser extracted a season the scanner missed).
-                    let now = crate::util::now_secs()?;
-                    tv_season::insert(
-                        &mut **tx,
-                        &tv_season::NewTvSeason {
-                            show_id: show.id.clone(),
-                            season_number,
-                            provider_id: None,
-                            created_at: now,
-                            updated_at: now,
-                        },
-                    )
-                    .await?
-                }
-            };
-
-            for &episode_number in &parsed.episodes {
-                media_item::link_to_season(
-                    tx,
-                    &LinkToSeasonParams {
-                        id: item_id.clone(),
-                        season_id: season.id.clone(),
-                        episode_number,
-                    },
-                )
-                .await?;
-            }
-        }
-
-        Ok(())
-    }
-
-    #[allow(dead_code)]
-    async fn write_music_linkage_in_tx(
-        &self,
-        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
-        item_id: ItemId,
-        metadata: &ProviderMetadata,
-        parsed: &ParsedFilename,
-    ) -> Result<(), EnrichmentError> {
-        let artist_name = metadata
-            .artist_credits
-            .first()
-            .map(|a| normalize_name(&a.name))
-            .or_else(|| parsed.artist_hint.as_ref().map(|n| normalize_name(n)));
-
-        if let Some(artist_name) = artist_name {
-            let artist =
-                match artist::find_by_name_case_insensitive(&mut **tx, &artist_name).await? {
-                    Some(a) => a,
-                    None => {
-                        let now = crate::util::now_secs()?;
-                        artist::insert(
-                            &mut **tx,
-                            &artist::NewArtist::builder()
-                                .name(artist_name)
-                                .provider_id(
-                                    metadata
-                                        .artist_credits
-                                        .first()
-                                        .and_then(|a| a.provider_id.clone()),
-                                )
-                                .provider(Some(metadata.provider.clone()))
-                                .created_at(now)
-                                .updated_at(now)
-                                .build()
-                                .map_err(EnrichmentError::Repository)?,
-                        )
-                        .await?
-                    }
-                };
-
-            let album_title = match &parsed.album_hint {
-                Some(hint) => normalize_name(hint),
-                None => return Ok(()),
-            };
-
-            let album = match album::find_by_artist_id_and_title(
-                &mut **tx,
-                artist.id.clone(),
-                &album_title,
-            )
-            .await?
-            {
-                Some(a) => a,
-                None => {
-                    let now = crate::util::now_secs()?;
-                    album::insert(
-                        tx,
-                        &album::NewAlbum::builder()
-                            .artist_id(artist.id)
-                            .title(album_title)
-                            .year(metadata.year)
-                            .provider_id(None)
-                            .created_at(now)
-                            .updated_at(now)
-                            .build()
-                            .map_err(EnrichmentError::Repository)?,
-                    )
-                    .await?
-                }
-            };
-
-            if let Some(track_number) = parsed.track_number {
-                media_item::link_to_album(
-                    tx,
-                    &LinkToAlbumParams {
-                        id: item_id,
-                        album_id: album.id,
-                        track_number,
-                    },
-                )
-                .await?;
-            }
-        }
-
-        Ok(())
-    }
-
-    #[allow(dead_code)]
-    async fn write_genres_in_tx(
-        &self,
-        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
-        item_id: ItemId,
-        genres: &[crate::metadata::ProviderGenre],
-    ) -> Result<(), EnrichmentError> {
-        // Clear old genre tags before writing new ones — prevents stale
-        // entries from accumulating across re-enrichment runs.
-        genre::clear_genres_for_item(&mut **tx, item_id.clone()).await?;
-
-        if genres.is_empty() {
-            return Ok(());
-        }
-
-        let now = crate::util::now_secs()?;
-
-        // Normalize and deduplicate names.
-        let names: Vec<String> = genres
-            .iter()
-            .map(|g| normalize_name(&g.name))
-            .collect::<HashSet<_>>()
-            .into_iter()
-            .collect();
-
-        // 1. Batch-lookup existing genres by exact (lowercase) name.
-        let existing = genre::find_by_names(&mut **tx, &names).await?;
-        let existing_map: HashMap<&str, GenreId> = existing
-            .iter()
-            .map(|g| (g.name.as_str(), g.id.clone()))
-            .collect();
-
-        // 2. Determine which are new and batch-insert them.
-        let new_names: Vec<&String> = names
-            .iter()
-            .filter(|n| !existing_map.contains_key(n.as_str()))
-            .collect();
-
-        let mut all_genre_ids: Vec<GenreId> = existing.iter().map(|g| g.id.clone()).collect();
-
-        if !new_names.is_empty() {
-            let new_genres: Vec<NewGenre> = new_names
-                .iter()
-                .map(|name| NewGenre {
-                    name: (*name).clone(),
-                    created_at: now,
-                    updated_at: now,
-                })
-                .collect();
-            let inserted = genre::insert_batch(&mut **tx, &new_genres).await?;
-            all_genre_ids.extend(inserted.iter().map(|g| g.id.clone()));
-        }
-
-        // 3. Batch-tag the item with all genre IDs in one query.
-        if !all_genre_ids.is_empty() {
-            let tags: Vec<NewMediaItemGenre> = all_genre_ids
-                .iter()
-                .map(|genre_id| NewMediaItemGenre {
-                    media_item_id: item_id.clone(),
-                    genre_id: genre_id.clone(),
-                    created_at: now,
-                })
-                .collect();
-            genre::tag_items_batch(&mut **tx, &tags).await?;
-        }
-
-        Ok(())
-    }
-
-    #[allow(dead_code)]
-    async fn write_cast_in_tx(
-        &self,
-        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
-        item_id: ItemId,
-        cast: &[crate::metadata::ProviderCastMember],
-    ) -> Result<(), EnrichmentError> {
-        // Clear old cast credits before writing new ones.
-        person::clear_cast_for_item(&mut **tx, item_id.clone()).await?;
-
-        if cast.is_empty() {
-            return Ok(());
-        }
-
-        let now = crate::util::now_secs()?;
-
-        // Normalize and deduplicate person names.
-        let names: Vec<String> = cast
-            .iter()
-            .map(|m| normalize_name(&m.name))
-            .collect::<HashSet<_>>()
-            .into_iter()
-            .collect();
-
-        // 1. Batch-lookup existing persons.
-        let existing = person::find_by_names(&mut **tx, &names).await?;
-        let existing_map: HashMap<&str, PersonId> = existing
-            .iter()
-            .map(|p| (p.name.as_str(), p.id.clone()))
-            .collect();
-
-        // 2. Determine which are new and batch-insert them.
-        let new_names: Vec<&String> = names
-            .iter()
-            .filter(|n| !existing_map.contains_key(n.as_str()))
-            .collect();
-
-        let mut all_person_ids: HashMap<String, PersonId> = existing
-            .iter()
-            .map(|p| (p.name.clone(), p.id.clone()))
-            .collect();
-
-        if !new_names.is_empty() {
-            let new_persons: Vec<NewPerson> = new_names
-                .iter()
-                .map(|name| NewPerson {
-                    name: (*name).clone(),
-                    provider_id: cast
-                        .iter()
-                        .find(|m| normalize_name(&m.name) == **name)
-                        .and_then(|m| m.provider_id.clone()),
-                    headshot_url: cast
-                        .iter()
-                        .find(|m| normalize_name(&m.name) == **name)
-                        .and_then(|m| m.image_url.clone()),
-                    created_at: now,
-                    updated_at: now,
-                })
-                .collect();
-            let inserted = person::insert_batch(&mut **tx, &new_persons).await?;
-            for p in inserted {
-                all_person_ids.insert(p.name.clone(), p.id);
-            }
-        }
-
-        // 3. Batch-credit all cast members in one query.
-        let credits: Vec<NewMediaItemCast> = cast
-            .iter()
-            .filter_map(|member| {
-                let name = normalize_name(&member.name);
-                all_person_ids.get(&name).map(|person_id| NewMediaItemCast {
-                    media_item_id: item_id.clone(),
-                    person_id: person_id.clone(),
-                    character_name: member.character.clone(),
-                    billing_order: member.order,
-                    created_at: now,
-                })
-            })
-            .collect();
-
-        if !credits.is_empty() {
-            person::credit_as_cast_batch(&mut **tx, &credits).await?;
-        }
-
-        Ok(())
-    }
-
-    #[allow(dead_code)]
-    async fn write_crew_in_tx(
-        &self,
-        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
-        item_id: ItemId,
-        crew: &[crate::metadata::ProviderCrewMember],
-    ) -> Result<(), EnrichmentError> {
-        // Clear old crew credits before writing new ones.
-        person::clear_crew_for_item(&mut **tx, item_id.clone()).await?;
-
-        if crew.is_empty() {
-            return Ok(());
-        }
-
-        let now = crate::util::now_secs()?;
-
-        // Normalize and deduplicate person names.
-        let names: Vec<String> = crew
-            .iter()
-            .map(|m| normalize_name(&m.name))
-            .collect::<HashSet<_>>()
-            .into_iter()
-            .collect();
-
-        // 1. Batch-lookup existing persons.
-        let existing = person::find_by_names(&mut **tx, &names).await?;
-        let existing_map: HashMap<&str, PersonId> = existing
-            .iter()
-            .map(|p| (p.name.as_str(), p.id.clone()))
-            .collect();
-
-        // 2. Determine which are new and batch-insert them.
-        let new_names: Vec<&String> = names
-            .iter()
-            .filter(|n| !existing_map.contains_key(n.as_str()))
-            .collect();
-
-        let mut all_person_ids: HashMap<String, PersonId> = existing
-            .iter()
-            .map(|p| (p.name.clone(), p.id.clone()))
-            .collect();
-
-        if !new_names.is_empty() {
-            let new_persons: Vec<NewPerson> = new_names
-                .iter()
-                .map(|name| NewPerson {
-                    name: (*name).clone(),
-                    provider_id: crew
-                        .iter()
-                        .find(|m| normalize_name(&m.name) == **name)
-                        .and_then(|m| m.provider_id.clone()),
-                    headshot_url: crew
-                        .iter()
-                        .find(|m| normalize_name(&m.name) == **name)
-                        .and_then(|m| m.image_url.clone()),
-                    created_at: now,
-                    updated_at: now,
-                })
-                .collect();
-            let inserted = person::insert_batch(&mut **tx, &new_persons).await?;
-            for p in inserted {
-                all_person_ids.insert(p.name.clone(), p.id);
-            }
-        }
-
-        // 3. Batch-credit all crew members in one query.
-        let credits: Vec<NewMediaItemCrew> = crew
-            .iter()
-            .filter_map(|member| {
-                let name = normalize_name(&member.name);
-                all_person_ids.get(&name).map(|person_id| NewMediaItemCrew {
-                    media_item_id: item_id.clone(),
-                    person_id: person_id.clone(),
-                    job: member.job.clone(),
-                    created_at: now,
-                })
-            })
-            .collect();
-
-        if !credits.is_empty() {
-            person::credit_as_crew_batch(&mut **tx, &credits).await?;
-        }
-
-        Ok(())
-    }
+    // ---- write helpers ----
+    //
+    // All write helpers now live in `crates/core/src/write_actor.rs`.
+    // The actor's `execute_enrich_item` / `write_tv_linkage` /
+    // `write_music_linkage` / `write_genres` / `write_cast` / `write_crew`
+    // supersede the old `*_in_tx` functions that took a raw transaction.
 }
 
 // ---------------------------------------------------------------------------
diff --git a/crates/mariner/src/main.rs b/crates/mariner/src/main.rs
index c674d4d..1b59fb6 100644
--- a/crates/mariner/src/main.rs
+++ b/crates/mariner/src/main.rs
@@ -252,6 +252,7 @@ async fn main() {
         pool.clone(),
         mariner_core::scanner::ScannerService::with_event_bus(pool.clone(), state.events.clone()),
         state.events.clone(),
+        Some(write_actor_handle.clone()),
     );
 
     // Enrichment pool: metadata (provider search + fetch + DB write).
