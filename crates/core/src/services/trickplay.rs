//! Trickplay thumbnail sprite service (MAR-044).
//!
//! Generates sprite sheets from video files during enrichment and serves
//! them on demand for seek-bar thumbnail previews. Generation runs **during
//! enrichment** (not on-demand like subtitles/probing) — a deliberate
//! divergence documented in MAR-044.

use crate::domain::ItemId;
use crate::models::error::ModelError;
use crate::models::media_item;
use crate::models::technical_info;
use crate::models::trickplay::{self as trickplay_repo, TrickplayData, TrickplaySpriteResult};
use crate::trickplay::{self as trickplay_mod, TrickplayFrame};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Maximum concurrent ffmpeg sprite-generation jobs.
const MAX_CONCURRENT_TRICKPLAY_JOBS: usize = 2;

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors specific to trickplay sprite generation and serving.
#[derive(Error, Debug)]
pub enum TrickplayServiceError {
    /// The media item does not exist.
    #[error("media item not found: {0}")]
    ItemNotFound(String),

    /// The source media file is missing from disk.
    #[error("source file missing: {0}")]
    FileMissing(String),

    /// Trickplay data has not been generated for this item yet.
    #[error("trickplay data not found for item: {0}")]
    TrickplayNotFound(String),

    /// Duration is not available — item must be probed first.
    #[error("duration not available for item {0} — probe it first")]
    NoDuration(String),

    /// The subprocess runner encountered an error.
    #[error("runner error: {0}")]
    Runner(#[from] trickplay_mod::TrickplayError),

    /// A database error occurred.
    #[error("database error: {0}")]
    Database(String),

    /// An I/O error occurred.
    #[error("I/O error: {0}")]
    Io(String),
}

impl From<ModelError> for TrickplayServiceError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::TrickplayNotFound(id) => TrickplayServiceError::TrickplayNotFound(id),
            ModelError::DatabaseError(msg) => TrickplayServiceError::Database(msg),
            other => TrickplayServiceError::Database(other.to_string()),
        }
    }
}

// ---------------------------------------------------------------------------
// Batch types
// ---------------------------------------------------------------------------

/// Input for a batch trickplay generation run.
#[derive(Debug, Clone)]
pub struct TrickplayInput {
    pub item_id: ItemId,
    pub path: PathBuf,
    pub mtime: i64,
}

/// Summary of a batch trickplay generation run.
#[derive(Debug, Default, Clone)]
pub struct TrickplayBatchReport {
    pub generated: usize,
    pub already_fresh: usize,
    pub failed: usize,
    pub failures: Vec<TrickplayFailure>,
}

/// Details about a single trickplay generation failure.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TrickplayFailure {
    pub item_id: ItemId,
    pub path: String,
    pub reason: String,
}

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

/// Trickplay sprite generation and serving capability (ADR-027).
#[derive(Clone)]
pub struct TrickplayService {
    pool: SqlitePool,
    runner: Arc<dyn trickplay_mod::TrickplayRunner>,
    cache_dir: PathBuf,
    interval_seconds: u32,
    thumb_width: u32,
    thumb_height: u32,
    tile_columns: u32,
    semaphore: Arc<Semaphore>,
    /// Per-item locks for on-demand generation — prevents concurrent spawns
    /// for the same item (same pattern as SubtitleService discovery_locks).
    generation_locks: Arc<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
}

impl TrickplayService {
    /// Create the service.
    pub fn new(
        pool: SqlitePool,
        runner: Arc<dyn trickplay_mod::TrickplayRunner>,
        cache_dir: PathBuf,
        interval_seconds: u32,
        thumb_width: u32,
        thumb_height: u32,
        tile_columns: u32,
    ) -> Self {
        Self {
            pool,
            runner,
            cache_dir,
            interval_seconds,
            thumb_width,
            thumb_height,
            tile_columns,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_TRICKPLAY_JOBS)),
            generation_locks: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    /// Access the database pool (for content-restriction checks in handlers).
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Generate trickplay data for one item.
    ///
    /// Reads `duration_seconds` from `media_technical_info` — the item must
    /// have been probed first. Freshness guard: skips if source mtime hasn't
    /// changed since last generation.
    pub async fn generate_if_needed(
        &self,
        item_id: ItemId,
        source_path: &Path,
        source_mtime: i64,
    ) -> Result<Option<TrickplayData>, TrickplayServiceError> {
        // Freshness check.
        match trickplay_repo::find_optional_by_media_item_id(&self.pool, item_id.clone()).await {
            Ok(Some(existing)) if existing.source_mtime == source_mtime => {
                tracing::debug!(
                    item_id = %item_id,
                    "trickplay sprite already fresh"
                );
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
            _ => { /* proceed with generation */ }
        }

        // Read duration from technical_info (must be probed first).
        let tech = technical_info::find_optional_by_media_item_id(&self.pool, item_id.clone())
            .await?
            .ok_or_else(|| TrickplayServiceError::NoDuration(item_id.to_string()))?;

        let duration = tech
            .duration_seconds
            .ok_or_else(|| TrickplayServiceError::NoDuration(item_id.to_string()))?;

        if duration <= 0.0 {
            return Err(TrickplayServiceError::NoDuration(item_id.to_string()));
        }

        // Compute frame count and tile rows.
        let frame_count = (duration / self.interval_seconds as f64).ceil() as u32;
        let tile_rows = trickplay_mod::tile_rows(frame_count, self.tile_columns);

        // Build the sprite output path.
        let item_dir = self.cache_dir.join(item_id.to_string());
        tokio::fs::create_dir_all(&item_dir)
            .await
            .map_err(|e| TrickplayServiceError::Io(e.to_string()))?;

        let sprite_filename = "sprite.jpg".to_string();
        let sprite_path = item_dir.join(&sprite_filename);

        // The path stored in the DB is relative to cache_dir: "{item_id}/sprite.jpg".
        let relative_sprite_path = format!("{}/sprite.jpg", item_id);

        // Build the manifest.
        let frames: Vec<TrickplayFrame> = trickplay_mod::build_manifest(
            frame_count,
            self.interval_seconds,
            self.thumb_width,
            self.thumb_height,
            self.tile_columns,
        );
        let manifest_json = trickplay_mod::manifest_to_json(&frames)?;

        // Gated through semaphore.
        let _permit = self.semaphore.acquire().await.map_err(|_| {
            TrickplayServiceError::Runner(trickplay_mod::TrickplayError::SpawnError(
                "trickplay semaphore closed".into(),
            ))
        })?;

        // Spawn ffmpeg. Semaphore already acquired; ffmpeg is an external
        // process — waiting for it is I/O, so this is fine in async context
        // (same pattern as probe/subtitle/transcode subprocess calls).
        let runner = Arc::clone(&self.runner);
        let input = source_path.to_path_buf();
        let output = sprite_path.clone();
        let interval = self.interval_seconds;
        let tw = self.thumb_width;
        let th = self.thumb_height;
        let tc = self.tile_columns;
        let tr = tile_rows;

        runner
            .generate_sprite(&input, &output, interval, tw, th, tc, tr)
            .await?;

        // Store the result.
        let result = TrickplaySpriteResult {
            frame_count: frame_count as i64,
            interval_seconds: self.interval_seconds as i64,
            thumb_width: self.thumb_width as i64,
            thumb_height: self.thumb_height as i64,
            tile_columns: self.tile_columns as i64,
            tile_rows: tile_rows as i64,
            sprite_path: relative_sprite_path,
            manifest_json,
        };

        let stored =
            trickplay_repo::store_trickplay_data(&self.pool, item_id, &result, source_mtime)
                .await?;

        Ok(Some(stored))
    }

    /// Serve the sprite sheet JPEG for a media item.
    pub async fn get_sprite_path(&self, item_id: ItemId) -> Result<PathBuf, TrickplayServiceError> {
        let data = trickplay_repo::find_by_media_item_id(&self.pool, item_id).await?;
        let path = self.cache_dir.join(&data.sprite_path);

        if !path.is_file() {
            return Err(TrickplayServiceError::FileMissing(
                path.display().to_string(),
            ));
        }

        Ok(path)
    }

    /// Return trickplay metadata for a media item.
    pub async fn get_metadata(
        &self,
        item_id: ItemId,
    ) -> Result<TrickplayData, TrickplayServiceError> {
        trickplay_repo::find_by_media_item_id(&self.pool, item_id)
            .await
            .map_err(Into::into)
    }

    /// Fire-and-forget on-demand generation (self-healing).
    ///
    /// Called when a serve endpoint gets a 404 — the item exists and has
    /// a duration (was probed), but trickplay data was never generated (or
    /// the enrichment pass was skipped/failed). Spawns a background task to
    /// generate the sprite so the next request succeeds. Does NOT block the
    /// current response — the client still gets a 404, but the data will be
    /// there by the time they retry.
    pub async fn generate_on_demand(&self, item_id: ItemId) {
        // Quick pre-check: if trickplay already exists, skip.
        if let Ok(Some(_)) =
            trickplay_repo::find_optional_by_media_item_id(&self.pool, item_id.clone()).await
        {
            return;
        }

        // Quick pre-check: need duration to generate; skip if not probed.
        let tech = match technical_info::find_optional_by_media_item_id(&self.pool, item_id.clone())
            .await
        {
            Ok(Some(t)) => t,
            _ => return,
        };
        if tech.duration_seconds.is_none() {
            return;
        }

        // Look up the item's filesystem path and mtime.
        let item = match media_item::find_by_id(&self.pool, item_id.clone()).await {
            Ok(i) => i,
            Err(_) => return,
        };

        let svc = self.clone();
        tokio::spawn(async move {
            let _lock = svc.acquire_generation_lock(item_id.clone()).await;
            // Double-check: another task may have generated it while we waited.
            if let Ok(Some(_)) =
                trickplay_repo::find_optional_by_media_item_id(&svc.pool, item_id.clone()).await
            {
                return;
            }
            match svc
                .generate_if_needed(item_id.clone(), Path::new(&item.path), item.mtime)
                .await
            {
                Ok(Some(_)) => {
                    tracing::info!(item_id = %item_id, "on-demand trickplay generation succeeded");
                }
                Ok(None) => { /* already fresh — raced */ }
                Err(e) => {
                    tracing::warn!(item_id = %item_id, error = %e, "on-demand trickplay generation failed");
                }
            }
        });
    }

    /// Acquire the per-item lock for on-demand generation.
    ///
    /// Same entry-locking scheme as `SubtitleService::acquire_discovery_lock`:
    /// the outer std Mutex guards a HashMap of per-item tokio Mutexes, held
    /// only for the lookup/insert; the inner tokio lock is held across the
    /// whole generation.
    async fn acquire_generation_lock(&self, item_id: ItemId) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut map = self
                .generation_locks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            map.entry(item_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        lock.lock_owned().await
    }

    /// Generate trickplay data for a batch of items (used by enrichment).
    pub async fn generate_batch(&self, inputs: &[TrickplayInput]) -> TrickplayBatchReport {
        let mut report = TrickplayBatchReport::default();

        for input in inputs {
            match self
                .generate_if_needed(input.item_id.clone(), &input.path, input.mtime)
                .await
            {
                Ok(Some(_)) => report.generated += 1,
                Ok(None) => report.already_fresh += 1,
                Err(e) => {
                    report.failed += 1;
                    tracing::warn!(
                        item_id = %input.item_id,
                        path = %input.path.display(),
                        error = %e,
                        "trickplay generation failed"
                    );
                    report.failures.push(TrickplayFailure {
                        item_id: input.item_id.clone(),
                        path: input.path.display().to_string(),
                        reason: e.to_string(),
                    });
                }
            }
        }

        report
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ItemId, LibraryId};
    use crate::models::library::{insert as insert_lib, LibraryType, NewLibrary};
    use crate::models::media_item::{self, NewMediaItem};
    use crate::models::technical_info;
    use crate::probe::ProbedTechnicalInfo;
    use crate::test_support::{now_secs, test_pool};
    use crate::trickplay::TrickplayRunner;
    use async_trait::async_trait;
    use sqlx::SqlitePool;
    use std::path::Path;
    use tempfile::TempDir;

    /// A stub runner that writes a minimal valid JPEG file instead of
    /// calling ffmpeg. Lets us exercise the full generate_if_needed path
    /// without requiring ffmpeg on PATH.
    struct StubTrickplayRunner;

    #[async_trait]
    impl TrickplayRunner for StubTrickplayRunner {
        async fn generate_sprite(
            &self,
            _input: &Path,
            output_path: &Path,
            _interval_seconds: u32,
            _thumb_width: u32,
            _thumb_height: u32,
            _tile_columns: u32,
            _tile_rows: u32,
        ) -> Result<(), crate::trickplay::TrickplayError> {
            // Write a minimal valid JPEG (1×1 pixel, ~631 bytes).
            // This is a real JPEG for the file-existence check in get_sprite_path.
            let minimal_jpeg: &[u8] = &[
                0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00,
                0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06,
                0x07, 0x06, 0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0a, 0x0c, 0x14, 0x0d,
                0x0c, 0x0b, 0x0b, 0x0c, 0x19, 0x12, 0x13, 0x0f, 0x14, 0x1d, 0x1a, 0x1f, 0x1e, 0x1d,
                0x1a, 0x1c, 0x1c, 0x20, 0x24, 0x2e, 0x27, 0x20, 0x22, 0x2c, 0x23, 0x1c, 0x1c, 0x28,
                0x37, 0x29, 0x2c, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1f, 0x27, 0x39, 0x3d, 0x38, 0x32,
                0x3c, 0x2e, 0x33, 0x34, 0x32, 0xff, 0xc0, 0x00, 0x0b, 0x08, 0x00, 0x01, 0x00, 0x01,
                0x01, 0x01, 0x11, 0x00, 0xff, 0xc4, 0x00, 0x1f, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01,
                0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
                0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0xff, 0xc4, 0x00, 0xb5, 0x10,
                0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05, 0x04, 0x04, 0x00, 0x00,
                0x01, 0x7d, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06,
                0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42,
                0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16,
                0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37,
                0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55,
                0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73,
                0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
                0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
                0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba,
                0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6,
                0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea,
                0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xff, 0xda, 0x00, 0x08,
                0x01, 0x01, 0x00, 0x00, 0x3f, 0x00, 0xd2, 0xcf, 0x20, 0xff, 0xd9,
            ];
            std::fs::write(output_path, minimal_jpeg)
                .map_err(|e| crate::trickplay::TrickplayError::SpawnError(e.to_string()))?;
            Ok(())
        }
    }

    fn now() -> i64 {
        now_secs()
    }

    async fn insert_test_library(pool: &SqlitePool) -> LibraryId {
        let t = now();
        insert_lib(
            pool,
            &NewLibrary {
                name: format!("test_lib_tp_{}", t),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library")
        .id
    }

    async fn insert_test_item(pool: &SqlitePool, library_id: LibraryId) -> ItemId {
        let t = now();
        media_item::insert(
            pool,
            &NewMediaItem::builder()
                .library_id(library_id)
                .path("/v/test.mkv".to_owned())
                .size(1024)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert item")
        .id
    }

    async fn insert_tech_info(pool: &SqlitePool, item_id: ItemId, duration: f64) {
        let probed = ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(duration),
            audio_tracks: vec![],
            subtitle_tracks: vec![],
        };
        technical_info::store_probe_result(pool, item_id, &probed)
            .await
            .expect("store probe result");
    }

    fn make_service(pool: SqlitePool, cache_dir: &TempDir) -> TrickplayService {
        TrickplayService::new(
            pool,
            Arc::new(StubTrickplayRunner),
            cache_dir.path().to_path_buf(),
            10,
            320,
            180,
            10,
        )
    }

    #[tokio::test]
    async fn generate_if_needed_produces_expected_frame_count() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib).await;
        // 125 seconds at 10s interval → 13 frames.
        insert_tech_info(&pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache);

        let result = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate")
            .expect("new data");

        assert_eq!(result.frame_count, 13);
        assert_eq!(result.interval_seconds, 10);
        assert_eq!(result.thumb_width, 320);
        assert_eq!(result.thumb_height, 180);
        assert_eq!(result.tile_columns, 10);
        // ceil(13/10) = 2 rows.
        assert_eq!(result.tile_rows, 2);
    }

    #[tokio::test]
    async fn manifest_correctly_maps_timestamps_to_positions() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib).await;
        // 25 seconds at 10s interval → 3 frames.
        insert_tech_info(&pool, item.clone(), 25.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache);

        let result = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate")
            .expect("new data");

        let frames: Vec<crate::trickplay::TrickplayFrame> =
            serde_json::from_str(&result.manifest_json).expect("parse manifest");
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].timestamp, 0.0);
        assert_eq!(frames[0].x, 0);
        assert_eq!(frames[0].y, 0);
        assert_eq!(frames[1].timestamp, 10.0);
        assert_eq!(frames[1].x, 320);
        assert_eq!(frames[1].y, 0);
        assert_eq!(frames[2].timestamp, 20.0);
        assert_eq!(frames[2].x, 640);
        assert_eq!(frames[2].y, 0);
    }

    #[tokio::test]
    async fn freshness_guard_skips_unchanged_mtime() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib).await;
        insert_tech_info(&pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache);

        // First run: generates.
        let r1 = svc
            .generate_if_needed(item.clone(), Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate");
        assert!(r1.is_some());

        // Second run with same mtime: skipped.
        let r2 = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate");
        assert!(r2.is_none(), "unchanged mtime should skip");
    }

    #[tokio::test]
    async fn changed_mtime_triggers_re_generation() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib).await;
        insert_tech_info(&pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache);

        // First run.
        let r1 = svc
            .generate_if_needed(item.clone(), Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate");
        assert!(r1.is_some());

        // Changed mtime: re-generates.
        let r2 = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 200)
            .await
            .expect("generate");
        assert!(r2.is_some(), "changed mtime should re-generate");
    }

    #[tokio::test]
    async fn item_without_duration_returns_error() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib).await;
        // No technical_info inserted — duration unavailable.
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache);

        let err = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 100)
            .await
            .expect_err("should fail without duration");
        assert!(matches!(err, TrickplayServiceError::NoDuration(_)));
    }

    #[tokio::test]
    async fn get_sprite_path_returns_stored_path() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib).await;
        insert_tech_info(&pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache);

        svc.generate_if_needed(item.clone(), Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate");

        let path = svc.get_sprite_path(item).await.expect("get path");
        assert!(path.is_file(), "sprite file should exist on disk");
    }

    #[tokio::test]
    async fn get_sprite_path_returns_not_found_for_missing() {
        let pool = test_pool().await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache);
        let missing = ItemId::new();

        let err = svc
            .get_sprite_path(missing)
            .await
            .expect_err("should be not found");
        assert!(matches!(err, TrickplayServiceError::TrickplayNotFound(_)));
    }

    #[tokio::test]
    async fn on_demand_generation_produces_data_after_spawn() {
        let pool = test_pool().await;
        let lib = insert_test_library(&pool).await;
        let item = insert_test_item(&pool, lib).await;
        insert_tech_info(&pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache);

        // Verify no trickplay data exists yet.
        let err = svc
            .get_metadata(item.clone())
            .await
            .expect_err("should be not found before generation");
        assert!(matches!(err, TrickplayServiceError::TrickplayNotFound(_)));

        // Trigger on-demand generation (this spawns a background task).
        svc.generate_on_demand(item.clone()).await;

        // Give the background task time to complete (it runs in a spawned task).
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;

        // Now the data should exist.
        let data = svc
            .get_metadata(item)
            .await
            .expect("data should exist after on-demand generation");
        assert_eq!(data.frame_count, 13);
    }
}
