//! Media marker service — skip intro/credits markers.
//!
//! Owns the read/manual-override use cases and the automatic detection
//! pipeline: the `IntroCreditsDetector` contract, the `MarkerAnalysisRunner`
//! that decodes audio windows, and the freshness-gated per-season analysis
//! service fed through the shared job queue.

use crate::services::ops::jobs::WATCHED_PRIORITY;
use crate::services::{EnqueueRequest, JobContext, JobError, JobOutcome, QueueError, QueueService};
use crate::{ItemId, LibraryId, SeasonId};
use async_trait::async_trait;
use mariner_db::models::{
    error::ModelError,
    marker_analysis::{
        AnalysisStatus, AttemptCountOp, MarkerAnalysis, find_by_season, mark_failed, mark_pending,
    },
    media_item,
    media_marker::{self, DetectionMethod, MarkerKind, MarkerSource, MediaMarker, NewMarker},
    technical_info, tv_season,
};
use mariner_db::write_actor::WriteActorHandle;
use mariner_markers::{
    BlackRun, DetectionOutcome, EpisodeSignals, Interval, IntroCreditsDetector, SimilarityDetector,
    fingerprint_pcm,
};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;
use tokio::sync::oneshot;

/// "Is this item being watched right now?" — wired to the HLS sessions.
type WatchGate = Arc<dyn Fn(&ItemId) -> bool + Send + Sync>;

/// Queue kind token for one season-analysis job.
pub const JOB_KIND: &str = "marker_analysis";

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum MarkerServiceError {
    #[error(transparent)]
    Model(#[from] ModelError),
    /// Times that violate the interval invariants or the probed duration.
    #[error("invalid marker: {0}")]
    InvalidMarker(String),
    /// A detection/analysis failure (extraction, fingerprinting, persistence).
    #[error("marker analysis failed: {0}")]
    Analysis(String),
}

/// A manual skip-marker interval: both ends required, because the end is the
/// skip target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkerTimes {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// Tri-state so a single-kind PUT never touches the other kind's manual layer:
/// `Leave` = absent from the request, `Clear` = explicit `null`, `Set` = times.
#[derive(Debug, Clone, Copy)]
pub enum ManualUpdate {
    Leave,
    Clear,
    Set(MarkerTimes),
}

/// The state the player polls on: `Absent`/`Pending` mean keep polling (analysis
/// was just enqueued or is in flight), `Completed`/`Failed` are terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerAnalysisState {
    Absent,
    Pending,
    Completed,
    Failed,
}

impl MarkerAnalysisState {
    pub fn as_str(&self) -> &'static str {
        match self {
            MarkerAnalysisState::Absent => "absent",
            MarkerAnalysisState::Pending => "pending",
            MarkerAnalysisState::Completed => "completed",
            MarkerAnalysisState::Failed => "failed",
        }
    }
}

#[derive(Clone)]
pub struct MarkerService {
    pool: SqlitePool,
    write_actor: WriteActorHandle,
}

impl MarkerService {
    pub fn new(pool: SqlitePool, write_actor: WriteActorHandle) -> Self {
        MarkerService { pool, write_actor }
    }

    /// Exposed for the parental-viewability gate in the API layer.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// A caller who cannot see the item's library gets the same not-found as a
    /// missing item, so there is no existence oracle. The gate runs BEFORE any
    /// read-side self-heal could spawn whole-season analysis for that item.
    pub async fn assert_item_accessible(
        &self,
        item_id: ItemId,
        is_admin: bool,
        user_id: &crate::UserId,
    ) -> Result<(), MarkerServiceError> {
        let item = mariner_db::models::media_item::find_by_id(&self.pool, item_id.clone()).await?;
        let allowed = crate::services::access::can_access_library(
            &self.pool,
            is_admin,
            user_id,
            &item.library_id,
        )
        .await
        .map_err(|e| MarkerServiceError::Model(ModelError::DatabaseError(e.to_string())))?;
        if !allowed {
            return Err(MarkerServiceError::Model(ModelError::MediaItemNotFound(
                item_id.to_string(),
            )));
        }
        Ok(())
    }

    /// Player precedence per kind: manual > detection > embedded, then by start
    /// time.
    pub async fn get_markers(
        &self,
        item_id: ItemId,
    ) -> Result<Vec<MediaMarker>, MarkerServiceError> {
        Ok(media_marker::find_by_item(&self.pool, item_id).await?)
    }

    /// Movies (no season — detection is TV-only) and absent rows report a
    /// terminal state.
    pub async fn analysis_status(&self, item_id: &ItemId) -> MarkerAnalysisState {
        let Some(season_id) =
            mariner_db::models::media_item::find_season_id(&self.pool, item_id.clone())
                .await
                .unwrap_or(None)
        else {
            return MarkerAnalysisState::Completed;
        };
        match mariner_db::models::marker_analysis::find_by_season(&self.pool, season_id).await {
            Ok(Some(row)) => match row.status {
                AnalysisStatus::Completed => MarkerAnalysisState::Completed,
                AnalysisStatus::Pending => MarkerAnalysisState::Pending,
                AnalysisStatus::Failed => MarkerAnalysisState::Failed,
            },
            _ => MarkerAnalysisState::Absent,
        }
    }

    /// Non-destructive per kind: [`ManualUpdate::Set`] replaces the `manual`
    /// layer (embedded and detection rows stay, hidden by precedence),
    /// [`ManualUpdate::Clear`] removes only that layer and restores the automatic
    /// markers, and [`ManualUpdate::Leave`] leaves the kind untouched.
    pub async fn set_manual_markers(
        &self,
        item_id: ItemId,
        intro: ManualUpdate,
        credits: ManualUpdate,
    ) -> Result<(), MarkerServiceError> {
        self.apply_manual_kind(item_id.clone(), MarkerKind::Intro, intro)
            .await?;
        self.apply_manual_kind(item_id, MarkerKind::Credits, credits)
            .await
    }

    async fn apply_manual_kind(
        &self,
        item_id: ItemId,
        kind: MarkerKind,
        update: ManualUpdate,
    ) -> Result<(), MarkerServiceError> {
        match update {
            ManualUpdate::Leave => Ok(()),
            ManualUpdate::Set(times) => {
                self.validate_times(item_id.clone(), &times).await?;
                let marker = NewMarker {
                    kind,
                    start_seconds: times.start_seconds,
                    end_seconds: Some(times.end_seconds),
                    source: MarkerSource::Manual,
                    confidence: None,
                    derived_from_chapter_id: None,
                    detection_method: None,
                };
                media_marker::replace_kind(
                    &self.write_actor,
                    item_id,
                    kind,
                    MarkerSource::Manual,
                    std::slice::from_ref(&marker),
                )
                .await?;
                Ok(())
            }
            ManualUpdate::Clear => {
                media_marker::clear_manual(&self.write_actor, item_id, kind).await?;
                Ok(())
            }
        }
    }

    /// Interval invariants: start >= 0, end > start, and end within the probed
    /// duration when known.
    async fn validate_times(
        &self,
        item_id: ItemId,
        times: &MarkerTimes,
    ) -> Result<(), MarkerServiceError> {
        if times.start_seconds < 0.0 {
            return Err(MarkerServiceError::InvalidMarker(
                "start_seconds must be >= 0".into(),
            ));
        }
        if times.end_seconds <= times.start_seconds {
            return Err(MarkerServiceError::InvalidMarker(
                "end_seconds must be greater than start_seconds".into(),
            ));
        }
        if let Some(info) =
            technical_info::find_optional_by_media_item_id(&self.pool, item_id).await?
            && let Some(duration) = info.duration_seconds
            && times.end_seconds > duration + 0.5
        {
            return Err(MarkerServiceError::InvalidMarker(format!(
                "end_seconds {} exceeds the item duration {}",
                times.end_seconds, duration
            )));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Automatic cross-episode detection
// ---------------------------------------------------------------------------

/// Decodes [offset, offset+window_seconds) of the item's primary audio stream to
/// mono s16le 8 kHz PCM, the input for [`fingerprint_pcm`].
///
/// `audio_track` is the probed ffprobe stream index (the item's primary audio, as
/// HLS/remux define it); `None` falls back to ffmpeg's default first audio
/// stream. Never guess from stream order here — the detector must analyze the
/// track the player presents, or markers describe audio the user never hears.
#[async_trait]
pub trait MarkerAnalysisRunner: Send + Sync {
    async fn extract_window(
        &self,
        path: &Path,
        offset: f64,
        window_seconds: u32,
        audio_track: Option<i64>,
    ) -> Result<Vec<u8>, MarkerServiceError>;

    /// The longest qualifying black-frame run in the window, `None` below
    /// `min_run_seconds`. Cost is bounded: a subsampled decode of the window,
    /// never a whole-file pass.
    ///
    /// Two-tier: `pic_th` is the relaxed phase-1 existence gate (text-over-black
    /// credits), `refine_pic_th` the strict threshold for the backward start
    /// refinement, where dark non-credits scenes can chain into the run.
    #[allow(clippy::too_many_arguments)]
    async fn detect_black_run(
        &self,
        path: &Path,
        offset: f64,
        window_seconds: u32,
        scan_fps: f64,
        min_run_seconds: f64,
        pic_th: f64,
        pix_th: f64,
        refine_pic_th: f64,
    ) -> Result<Option<BlackRun>, MarkerServiceError>;

    /// Start of the last quiet stretch ≥ 2 s in the window — a boundary hint,
    /// never a marker. Must come from the same track that was fingerprinted.
    async fn detect_silence(
        &self,
        path: &Path,
        offset: f64,
        window_seconds: u32,
        audio_track: Option<i64>,
    ) -> Result<Option<f64>, MarkerServiceError>;
}

/// The audio window is an audio-only decode; the structural pass is a subsampled
/// blackdetect over the credits window only.
#[derive(Debug, Clone, Default)]
pub struct FfmpegMarkerAnalysisRunner;

#[async_trait]
impl MarkerAnalysisRunner for FfmpegMarkerAnalysisRunner {
    async fn extract_window(
        &self,
        path: &Path,
        offset: f64,
        window_seconds: u32,
        audio_track: Option<i64>,
    ) -> Result<Vec<u8>, MarkerServiceError> {
        mariner_media::markers::FfmpegMarkerExtractor
            .extract_window(path, offset, window_seconds, audio_track)
            .await
            .map_err(map_extract_error)
    }

    async fn detect_black_run(
        &self,
        path: &Path,
        offset: f64,
        window_seconds: u32,
        scan_fps: f64,
        min_run_seconds: f64,
        pic_th: f64,
        pix_th: f64,
        refine_pic_th: f64,
    ) -> Result<Option<BlackRun>, MarkerServiceError> {
        mariner_media::markers::FfmpegMarkerExtractor
            .detect_black_run(
                path,
                offset,
                window_seconds,
                scan_fps,
                min_run_seconds,
                pic_th,
                pix_th,
                refine_pic_th,
            )
            .await
            .map_err(map_extract_error)
    }

    async fn detect_silence(
        &self,
        path: &Path,
        offset: f64,
        window_seconds: u32,
        audio_track: Option<i64>,
    ) -> Result<Option<f64>, MarkerServiceError> {
        mariner_media::markers::FfmpegMarkerExtractor
            .detect_silence(path, offset, window_seconds, audio_track)
            .await
            .map_err(map_extract_error)
    }
}

fn map_extract_error(e: mariner_media::markers::MarkerExtractError) -> MarkerServiceError {
    MarkerServiceError::Analysis(e.to_string())
}

// ---------------------------------------------------------------------------
// Phase 2B — per-season analysis service + on-demand queue
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct MarkerPoolStatus {
    pub queue_depth: u64,
    pub total_processed: u64,
    pub completed: u64,
    pub failed: u64,
}

/// Routing outcome for one season; the sweep needs to stop when the queue is
/// full instead of churning.
enum SeasonEnqueue {
    /// A task is queued (accepted by this call, or already in flight).
    Queued,
    /// Not enqueued: fresh, unshaped, no queue, or nothing to do.
    NotNeeded,
    /// The shared queue is full — the pass should stop.
    PoolFull,
}

/// The `jobs` table is the authoritative queue; these only drive the panel's
/// aggregate view.
#[derive(Default)]
struct MarkerCounters {
    enqueued: AtomicU64,
    processed: AtomicU64,
    completed: AtomicU64,
    failed: AtomicU64,
}

/// Structural credits detection tuning: single-episode black-frame evidence for
/// credits whose music is episode-specific.
#[derive(Debug, Clone, Copy)]
pub struct StructuralConfig {
    /// Independent of audio `auto_detect`, so either can be disabled alone.
    pub auto_detect: bool,
    /// Minimum sustained black-run length (s) inside the credits window. Not the
    /// real FP gate — a narrative fade deep inside the window fails
    /// `end_anchor_seconds` regardless of length.
    pub min_run_seconds: u32,
    /// A run qualifies only when it ends within this many seconds of the file
    /// end, which rejects narrative fades far from EOF that pass the length gate.
    pub end_anchor_seconds: u32,
    /// Black-frame sampling rate (fps) — precision versus decode cost.
    pub scan_fps: f64,
    /// Silence narrows where the search starts — a hint, never a requirement.
    pub use_silence_hint: bool,
    /// Phase-1 existence gate, corpus-validated at 0.90: 0.80 admitted dark
    /// non-credits scenes without recovering text-over-black credits. Kept
    /// distinct from the refine threshold so phase 1 can be relaxed alone.
    pub blackdetect_pic_th: f64,
    /// The strict ratio for the start-refinement probe — that chain is where dark
    /// non-credits scenes creep in, so it stays at 0.90 even if phase 1 relaxes.
    pub blackdetect_refine_pic_th: f64,
    /// ffmpeg `blackdetect` per-pixel threshold.
    pub blackdetect_pix_th: f64,
}

impl Default for StructuralConfig {
    fn default() -> Self {
        StructuralConfig {
            auto_detect: true,
            min_run_seconds: 25,
            end_anchor_seconds: 120,
            scan_fps: 1.0,
            use_silence_hint: false,
            blackdetect_pic_th: 0.90,
            blackdetect_refine_pic_th: 0.90,
            blackdetect_pix_th: 0.10,
        }
    }
}

/// Audio-analysis + retry tuning for [`MarkerAnalysisService`], fed from
/// `[markers]` config. The authoritative defaults live in
/// `config::MarkersConfig`.
#[derive(Debug, Clone)]
pub struct AnalysisSettings {
    pub intro_window_seconds: u32,
    /// Cap in seconds; the window is anchored to the end of the file.
    pub credits_window_seconds: u32,
    /// Binds only below 2× the cap (short-form content).
    pub intro_window_fraction: f64,
    pub credits_window_fraction: f64,
    pub min_episodes_for_detection: u32,
    /// Fraction of *other* episodes that must agree per position.
    pub consensus_ratio: f64,
    /// Hamming bound for "the same second of audio".
    pub fingerprint_tolerance: u32,
    /// Season-coverage classification prior.
    pub min_season_coverage: f64,
    pub max_analysis_attempts: u32,
    pub analysis_backoff_base_seconds: u64,
}

#[derive(Clone)]
pub struct MarkerAnalysisService {
    pool: SqlitePool,
    write_actor: WriteActorHandle,
    runner: Arc<dyn MarkerAnalysisRunner>,
    detector: Arc<dyn IntroCreditsDetector>,
    /// Shared so the executor captured by the job registry sees the queue
    /// attached later in boot.
    queue: Arc<std::sync::OnceLock<QueueService>>,
    max_concurrent: usize,
    counters: Arc<MarkerCounters>,
    /// Algorithm version — bump to force a library-wide re-analysis.
    algorithm_version: i64,
    settings: AnalysisSettings,
    /// Fused with the audio verdict per episode, not a fallback.
    structural: StructuralConfig,
    /// The season containing a watched item is enqueued at [`WATCHED_PRIORITY`]
    /// so the politeness gate runs it during playback and defers the rest.
    watch_gate: Arc<std::sync::OnceLock<WatchGate>>,
}

impl MarkerAnalysisService {
    pub fn new(
        pool: SqlitePool,
        write_actor: WriteActorHandle,
        algorithm_version: i64,
        settings: AnalysisSettings,
        structural: StructuralConfig,
    ) -> Self {
        MarkerAnalysisService {
            pool,
            write_actor,
            runner: Arc::new(FfmpegMarkerAnalysisRunner),
            detector: Arc::new(SimilarityDetector::new(
                settings.consensus_ratio,
                settings.min_episodes_for_detection as usize,
                settings.fingerprint_tolerance,
                settings.min_season_coverage,
            )),
            queue: Arc::new(std::sync::OnceLock::new()),
            max_concurrent: 1,
            counters: Arc::new(MarkerCounters::default()),
            algorithm_version,
            settings,
            structural,
            watch_gate: Arc::new(std::sync::OnceLock::new()),
        }
    }

    /// Override the extraction runner (tests, or a future non-ffmpeg backend).
    pub fn with_runner(mut self, runner: Arc<dyn MarkerAnalysisRunner>) -> Self {
        self.runner = runner;
        self
    }

    /// Override the detector (experiments behind the stable contract).
    pub fn with_detector(mut self, detector: Arc<dyn IntroCreditsDetector>) -> Self {
        self.detector = detector;
        self
    }

    /// Exposed so the status route can query failed rows.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Failed (show, season) rows of a library, for the status route's
    /// "surfaced for investigation" list.
    pub async fn failed_by_library(
        &self,
        library_id: LibraryId,
        page: crate::PageWindow,
    ) -> Result<
        crate::Page<mariner_db::models::marker_analysis::FailedAnalysisRow>,
        MarkerServiceError,
    > {
        Ok(page.finish(
            mariner_db::models::marker_analysis::find_failed_by_library_id(
                &self.pool, library_id, page,
            )
            .await?,
        ))
    }

    /// Shared by every clone, so the captured executor becomes queue-aware once
    /// boot attaches the queue.
    pub fn with_queue(self, queue: QueueService) -> Self {
        let _ = self.queue.set(queue);
        self
    }

    /// Per-kind queue concurrency (`[markers] max_concurrent`).
    pub fn with_max_concurrent(mut self, max_concurrent: usize) -> Self {
        self.max_concurrent = max_concurrent.max(1);
        self
    }

    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    /// Attach the "item is being watched now" signal (wired to `HlsService`).
    pub fn with_watch_gate(self, gate: WatchGate) -> Self {
        let _ = self.watch_gate.set(gate);
        self
    }

    fn queue(&self) -> Option<&QueueService> {
        self.queue.get()
    }

    fn is_watched(&self, item_id: &ItemId) -> bool {
        self.watch_gate.get().is_some_and(|gate| gate(item_id))
    }

    pub fn status(&self) -> MarkerPoolStatus {
        let processed = self.counters.processed.load(Ordering::Relaxed);
        MarkerPoolStatus {
            queue_depth: self
                .counters
                .enqueued
                .load(Ordering::Relaxed)
                .saturating_sub(processed),
            total_processed: processed,
            completed: self.counters.completed.load(Ordering::Relaxed),
            failed: self.counters.failed.load(Ordering::Relaxed),
        }
    }

    pub async fn run_job(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        if ctx.is_cancelled() {
            return Ok(JobOutcome::default());
        }
        let subject = ctx
            .subject
            .as_deref()
            .ok_or_else(|| JobError::new("marker analysis job requires a season subject"))?;
        let season_id = SeasonId::parse_str(subject).map_err(|e| JobError::new(e.to_string()))?;
        let outcome = self.analyze_season(&season_id).await;
        self.counters.processed.fetch_add(1, Ordering::Relaxed);
        match outcome {
            Ok(()) => {
                self.counters.completed.fetch_add(1, Ordering::Relaxed);
                Ok(JobOutcome {
                    summary: Some(format!("season {season_id} analyzed")),
                })
            }
            Err(error) => {
                self.counters.failed.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(%season_id, error = %error, "marker analysis job failed");
                Err(JobError::new(error.to_string()))
            }
        }
    }

    /// Resolve the item's season and funnel through the single freshness
    /// predicate. No-op for movies (no season).
    pub async fn ensure_season_analyzed(&self, item_id: ItemId) {
        let Some(season_id) = mariner_db::models::media_item::find_season_id(&self.pool, item_id)
            .await
            .unwrap_or(None)
        else {
            return;
        };
        self.maybe_enqueue_season(season_id).await;
    }

    /// The single predicate every trigger funnels through (GET-markers self-heal
    /// and the admin sweep). No episode-count floor, because structural credits
    /// still work below `min_episodes_for_detection`. Returns whether the queue
    /// accepted a task.
    pub async fn maybe_enqueue_season(&self, season_id: SeasonId) -> bool {
        matches!(
            self.maybe_enqueue_inner(&season_id).await,
            SeasonEnqueue::Queued
        )
    }

    /// Returns whether a fresh job was created (an active duplicate coalesces and
    /// reports `false`). `QueueError::Full` propagates so the sweep can stop.
    async fn submit_season(
        &self,
        show_id: &crate::ShowId,
        season_id: &SeasonId,
    ) -> Result<bool, QueueError> {
        let Some(queue) = self.queue() else {
            return Ok(false);
        };
        let item_ids = self.season_item_ids(season_id).await;
        let mut request = EnqueueRequest::new(JOB_KIND)
            .subject(Some(season_id.to_string()))
            .config(serde_json::json!({
                "show_id": show_id.to_string(),
                "item_ids": item_ids.iter().map(ToString::to_string).collect::<Vec<_>>(),
            }))
            .dedupe_key(Some(format!("{JOB_KIND}:{season_id}")));
        if item_ids.iter().any(|id| self.is_watched(id)) {
            request.priority_override = Some(WATCHED_PRIORITY);
        }
        let outcome = queue.enqueue(request).await?;
        if outcome.is_created() {
            self.counters.enqueued.fetch_add(1, Ordering::Relaxed);
        }
        Ok(outcome.is_created())
    }

    /// Freshness predicate → queue accept → durable `pending` row, in that order:
    /// a full queue must not leave a phantom `pending` row, and a crash between
    /// accept and the row write recovers because the next trigger re-enqueues.
    async fn maybe_enqueue_inner(&self, season_id: &SeasonId) -> SeasonEnqueue {
        if self.queue().is_none() {
            return SeasonEnqueue::NotNeeded;
        }
        let Some((show_id, count)) = self.season_shape(season_id).await else {
            return SeasonEnqueue::NotNeeded;
        };
        let fingerprint = match self.episode_set_fingerprint(season_id).await {
            Ok(f) => f,
            Err(_) => return SeasonEnqueue::NotNeeded,
        };
        let row = match find_by_season(&self.pool, season_id.clone()).await {
            Ok(row) => row,
            Err(_) => return SeasonEnqueue::NotNeeded,
        };
        if row
            .as_ref()
            .is_some_and(|r| self.season_is_fresh(r, &fingerprint))
        {
            return SeasonEnqueue::NotNeeded;
        }
        // A re-enqueue with unchanged evidence (due retry, crash recovery) must
        // preserve the stored count so the ceiling engages; anything else starts
        // fresh at zero.
        let attempts = match &row {
            Some(r)
                if r.episode_set_hash == fingerprint
                    && r.algorithm_version == self.algorithm_version =>
            {
                AttemptCountOp::Preserve
            }
            _ => AttemptCountOp::Reset,
        };
        match self.submit_season(&show_id, season_id).await {
            Ok(created) => {
                if created {
                    // The DB is the queue: a crash during analysis leaves this
                    // pending and the next trigger re-enqueues.
                    let _ = mark_pending(
                        &self.write_actor,
                        &show_id,
                        season_id.clone(),
                        count,
                        fingerprint,
                        self.algorithm_version,
                        attempts,
                    )
                    .await;
                }
                SeasonEnqueue::Queued
            }
            Err(QueueError::Full) => SeasonEnqueue::PoolFull,
            Err(_) => SeasonEnqueue::NotNeeded,
        }
    }

    /// Admin force re-analysis: reset the retry gate FIRST (`mark_pending` zeroes
    /// `attempt_count` and sets `pending`), so even a full queue leaves a row
    /// that gets the season enqueued past its old ceiling.
    pub async fn force_analyze_season(&self, season_id: SeasonId) -> bool {
        matches!(self.force_enqueue(&season_id).await, SeasonEnqueue::Queued)
    }

    async fn force_enqueue(&self, season_id: &SeasonId) -> SeasonEnqueue {
        if self.queue().is_none() {
            return SeasonEnqueue::NotNeeded;
        }
        let Some((show_id, count)) = self.season_shape(season_id).await else {
            return SeasonEnqueue::NotNeeded;
        };
        let Ok(fingerprint) = self.episode_set_fingerprint(season_id).await else {
            return SeasonEnqueue::NotNeeded;
        };
        let _ = mark_pending(
            &self.write_actor,
            &show_id,
            season_id.clone(),
            count,
            fingerprint,
            self.algorithm_version,
            AttemptCountOp::Reset,
        )
        .await;
        match self.submit_season(&show_id, season_id).await {
            Ok(_) => SeasonEnqueue::Queued,
            Err(QueueError::Full) => SeasonEnqueue::PoolFull,
            Err(_) => SeasonEnqueue::NotNeeded,
        }
    }

    /// Enqueue every candidate season of a library through the single predicate,
    /// capped by `max`; returns `(candidates, enqueued)`. `force_failed` resets
    /// the retry gate of each candidate first. Stops at the first full queue —
    /// later candidates would only burn DB reads before being dropped.
    pub async fn sweep_library(
        &self,
        library_id: LibraryId,
        force_failed: bool,
        max: usize,
    ) -> (usize, usize) {
        let candidates = media_item::find_season_ids_needing_analysis(&self.pool, library_id)
            .await
            .unwrap_or_default();
        let mut enqueued = 0usize;
        for season_id in candidates.iter().take(max) {
            let outcome = if force_failed {
                self.force_enqueue(season_id).await
            } else {
                self.maybe_enqueue_inner(season_id).await
            };
            match outcome {
                SeasonEnqueue::Queued => enqueued += 1,
                SeasonEnqueue::PoolFull => break,
                SeasonEnqueue::NotNeeded => {}
            }
        }
        (candidates.len(), enqueued)
    }

    /// Is the season already fresh (skip enqueue)?
    ///
    /// `completed` + matching hash/version → fresh (including nothing-found);
    /// `pending` → never (crash recovery); `failed` → fresh exactly when no retry
    /// is due (past the ceiling or still in backoff). New evidence — a hash or
    /// version change — always resets the gate.
    fn season_is_fresh(&self, row: &MarkerAnalysis, fingerprint: &str) -> bool {
        let hash_ok = row.episode_set_hash == fingerprint;
        let version_ok = row.algorithm_version == self.algorithm_version;
        match row.status {
            AnalysisStatus::Completed => hash_ok && version_ok,
            AnalysisStatus::Pending => false,
            AnalysisStatus::Failed => {
                let new_evidence = !hash_ok || !version_ok;
                !new_evidence && !self.retry_allowed(row)
            }
        }
    }

    /// Exponential backoff with a hard ceiling; fingerprint changes are the
    /// caller's business.
    fn retry_allowed(&self, row: &MarkerAnalysis) -> bool {
        retry_allowed(
            row.attempt_count,
            row.analyzed_at,
            self.settings.max_analysis_attempts,
            self.settings.analysis_backoff_base_seconds,
            crate::util::now_secs().unwrap_or(i64::MAX),
        )
    }

    async fn season_shape(&self, season_id: &SeasonId) -> Option<(crate::ShowId, i64)> {
        let season = tv_season::find_by_id(&self.pool, season_id.clone())
            .await
            .ok()?;
        let items = media_item::find_by_season_id(&self.pool, season_id.clone())
            .await
            .ok()?;
        let item_ids: Vec<ItemId> = items.iter().map(|item| item.id.clone()).collect();
        // A failed batch read degrades to an empty map, so unreadable items are
        // skipped rather than failing the season.
        let infos = technical_info::find_for_items_batch(&self.pool, &item_ids)
            .await
            .unwrap_or_default();
        let count = items
            .iter()
            .filter(|item| {
                infos
                    .get(&item.id)
                    .is_some_and(|info| info.duration_seconds.is_some())
            })
            .count() as i64;
        Some((season.show_id, count))
    }

    /// The politeness gate's per-season input: a watched season analyzes during
    /// playback.
    async fn season_item_ids(&self, season_id: &SeasonId) -> Vec<ItemId> {
        match media_item::find_by_season_id(&self.pool, season_id.clone()).await {
            Ok(items) => items.into_iter().map(|i| i.id).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Stable hash of the season's `(episode_id, mtime, size, duration)` entries
    /// — the freshness/invalidation identity.
    async fn episode_set_fingerprint(
        &self,
        season_id: &SeasonId,
    ) -> Result<String, MarkerServiceError> {
        let items = media_item::find_by_season_id(&self.pool, season_id.clone()).await?;
        let item_ids: Vec<ItemId> = items.iter().map(|item| item.id.clone()).collect();
        let infos = technical_info::find_for_items_batch(&self.pool, &item_ids).await?;
        let mut entries = Vec::new();
        for item in &items {
            let duration = infos
                .get(&item.id)
                .and_then(|info| info.duration_seconds)
                .unwrap_or(0.0);
            entries.push(format!(
                "{}:{}:{}:{}",
                item.id, item.mtime, item.size, duration
            ));
        }
        entries.sort();
        Ok(mariner_markers::stable_hash(&entries.join("\n")))
    }

    /// The per-season pass: extract windows, fingerprint, detect, write markers,
    /// record status. Per-episode extraction failures degrade to non-voting;
    /// analysis-level failures record `failed`.
    pub async fn analyze_season(&self, season_id: &SeasonId) -> Result<(), MarkerServiceError> {
        let items = media_item::find_by_season_id(&self.pool, season_id.clone()).await?;
        let season = tv_season::find_by_id(&self.pool, season_id.clone()).await?;
        let item_ids: Vec<ItemId> = items.iter().map(|item| item.id.clone()).collect();
        let infos = technical_info::find_for_items_batch(&self.pool, &item_ids).await?;

        let mut signals: Vec<EpisodeSignals> = Vec::new();
        for item in &items {
            let Some(info) = infos.get(&item.id) else {
                continue;
            };
            let Some(duration) = info.duration_seconds else {
                continue;
            };
            if duration < 60.0 {
                continue;
            }
            // The probed primary audio track (first by index, as HLS/remux define
            // it); `None` falls back to `0:a:0` in the runner. The eval
            // diagnostics record index + language so a low-recall season can be
            // checked for track-selection mismatch.
            let audio_track =
                technical_info::find_audio_tracks_by_media_item_id(&self.pool, item.id.clone())
                    .await
                    .ok()
                    .and_then(|tracks| tracks.first().map(|t| t.track_index));
            // Computed as a pair: independent floors overlapped the windows for
            // 60–120 s episodes and extracted the same audio twice.
            let (intro_window, credits_window) = window_pair(
                duration,
                self.settings.intro_window_seconds,
                self.settings.intro_window_fraction,
                self.settings.credits_window_seconds,
                self.settings.credits_window_fraction,
            );

            // One episode's extraction failure must not fail the season.
            let opening = match self
                .runner
                .extract_window(Path::new(&item.path), 0.0, intro_window, audio_track)
                .await
            {
                Ok(pcm) => fingerprint_pcm(&pcm),
                Err(e) => {
                    tracing::debug!(%item.id, error = %e, "marker: opening extraction failed — episode does not vote");
                    continue;
                }
            };
            let closing = match self
                .runner
                .extract_window(
                    Path::new(&item.path),
                    (duration - credits_window as f64).max(0.0),
                    credits_window,
                    audio_track,
                )
                .await
            {
                Ok(pcm) => fingerprint_pcm(&pcm),
                Err(e) => {
                    tracing::debug!(%item.id, error = %e, "marker: closing extraction failed — episode does not vote");
                    continue;
                }
            };
            signals.push(EpisodeSignals {
                item_id: item.id.clone(),
                duration_seconds: duration,
                opening,
                closing,
                credits_window_len: credits_window,
            });
        }

        // Audio consensus, skipped below the episode floor (structural credits
        // still run). The pairwise alignment is CPU-bound and scales with the
        // season, so it goes off the async worker thread.
        let outcome = if signals.len() < self.settings.min_episodes_for_detection as usize {
            None
        } else {
            let detector = Arc::clone(&self.detector);
            let signals_for_detect = signals.clone();
            let detected =
                tokio::task::spawn_blocking(move || detector.detect(&signals_for_detect))
                    .await
                    .map_err(|e| {
                        MarkerServiceError::Analysis(format!("detector task panicked: {e}"))
                    })?;
            Some(detected)
        };

        // Runs for EVERY episode — evidence is fused per episode below. Never
        // gated by the consensus floor.
        let structural = if self.structural.auto_detect {
            self.structural_credits_pass(&items, &infos).await
        } else {
            Vec::new()
        };

        // Audio consensus can find only a shared subset of the credits, so
        // neither signal wins unconditionally — see `fuse_credits`.
        let structural_by_item: HashMap<ItemId, (Interval, f64)> = structural
            .into_iter()
            .map(|(id, intv, conf)| (id, (intv, conf)))
            .collect();
        let mut fused_credits: Vec<(ItemId, Interval, CreditsMethod, f64)> = Vec::new();
        if let Some(outcome) = outcome.as_ref() {
            for (signal, credits) in signals.iter().zip(outcome.credits.iter()) {
                let audio = credits.map(|intv| (intv, outcome.confidence));
                let structural_opt = structural_by_item.get(&signal.item_id).copied();
                if let Some(decision) = fuse_credits(audio, structural_opt) {
                    fused_credits.push((
                        signal.item_id.clone(),
                        decision.interval,
                        decision.method,
                        decision.confidence,
                    ));
                }
            }
        }
        // Episodes the audio pass never reached (extraction failure, below-floor
        // season) — structural stands alone.
        for (item_id, (intv, conf)) in structural_by_item {
            if !fused_credits.iter().any(|(id, _, _, _)| *id == item_id) {
                fused_credits.push((item_id, intv, CreditsMethod::Structural, conf));
            }
        }

        let result = self
            .record_completed(
                season_id,
                &season.show_id,
                &items,
                &signals,
                outcome.as_ref(),
                &fused_credits,
            )
            .await;
        if let Err(e) = result {
            // Recorded as `failed`, never conflated with "nothing found", so
            // retries stay gated.
            let fingerprint = self
                .episode_set_fingerprint(season_id)
                .await
                .unwrap_or_else(|_| "unavailable".into());
            let _ = mark_failed(
                &self.write_actor,
                &season.show_id,
                season_id.clone(),
                fingerprint,
                self.algorithm_version,
                signals.len() as i64,
                e.to_string(),
            )
            .await;
            return Err(e);
        }
        Ok(())
    }

    /// Scan every episode's credits window for a sustained black-frame run.
    ///
    /// Not a fallback: structural runs even where audio succeeded, or a partial
    /// audio marker (the shared tail) would preempt the fuller structural one.
    /// Credits-only, never gated by the consensus floor. Per-episode failures
    /// degrade to non-voting. Returns `(item_id, interval, confidence)`.
    async fn structural_credits_pass(
        &self,
        items: &[mariner_db::models::media_item::MediaItem],
        infos: &HashMap<ItemId, technical_info::MediaTechnicalInfo>,
    ) -> Vec<(ItemId, Interval, f64)> {
        let mut found = Vec::new();
        for item in items {
            let Some(info) = infos.get(&item.id) else {
                continue;
            };
            let Some(duration) = info.duration_seconds else {
                continue;
            };
            if duration < 60.0 {
                continue;
            }
            // Same track as the audio pass — the hint must match the fingerprint.
            let audio_track =
                technical_info::find_audio_tracks_by_media_item_id(&self.pool, item.id.clone())
                    .await
                    .ok()
                    .and_then(|tracks| tracks.first().map(|t| t.track_index));
            let credits_window = window_for(
                duration,
                self.settings.credits_window_seconds,
                self.settings.credits_window_fraction,
            );
            let offset = (duration - credits_window as f64).max(0.0);

            // Silence narrows where to look, never gates: the last quiet beat is
            // usually the credits boundary, and starting there skips an earlier
            // narrative fade-to-black.
            let search_start = if self.structural.use_silence_hint {
                self.runner
                    .detect_silence(Path::new(&item.path), offset, credits_window, audio_track)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or(0.0)
                    .clamp(0.0, credits_window as f64)
            } else {
                0.0
            };
            let remaining = (credits_window as f64 - search_start).max(1.0) as u32;
            let run = match self
                .runner
                .detect_black_run(
                    Path::new(&item.path),
                    offset + search_start,
                    remaining,
                    self.structural.scan_fps,
                    self.structural.min_run_seconds as f64,
                    self.structural.blackdetect_pic_th,
                    self.structural.blackdetect_pix_th,
                    self.structural.blackdetect_refine_pic_th,
                )
                .await
            {
                Ok(Some(run)) => run,
                Ok(None) => continue,
                Err(e) => {
                    // One episode's structural failure must not fail the season.
                    tracing::debug!(%item.id, error = %e, "marker: structural scan failed — episode skipped");
                    continue;
                }
            };
            let start = offset + search_start + run.start_seconds;
            let end = offset + search_start + run.end_seconds;
            // End-anchor gate: a narrative fade deep inside the credits window
            // passes the length gate but sits far from EOF, while real credits end
            // within ~104 s of it.
            if (duration - end).max(0.0) > self.structural.end_anchor_seconds as f64 {
                tracing::debug!(
                    %item.id,
                    end_distance = (duration - end).max(0.0),
                    "marker: structural run too far from file end — rejected"
                );
                continue;
            }
            let confidence = ((end - start) / credits_window as f64).clamp(0.0, 1.0); // diagnostic only
            found.push((
                item.id.clone(),
                Interval {
                    start_seconds: start,
                    end_seconds: end,
                },
                confidence,
            ));
        }
        found
    }

    /// Write detection markers and mark the season `completed` (`outcome == None`
    /// means nothing found on the audio side). `credits` carries the per-episode
    /// fused decision.
    ///
    /// Every item's `detection` layer of BOTH kinds is REPLACED — an episode with
    /// no decision gets an empty slice — so a re-analysis cannot leave stale rows
    /// from an earlier algorithm version or episode set. Manual and embedded rows
    /// are untouched.
    async fn record_completed(
        &self,
        season_id: &SeasonId,
        show_id: &crate::ShowId,
        items: &[mariner_db::models::media_item::MediaItem],
        signals: &[EpisodeSignals],
        outcome: Option<&DetectionOutcome>,
        credits: &[(ItemId, Interval, CreditsMethod, f64)],
    ) -> Result<(), MarkerServiceError> {
        let episode_count = signals.len() as i64;
        let (mut intro_found, mut credits_found) = (false, false);
        let audio_confidence = outcome.map(|o| o.confidence).unwrap_or(0.0);

        // Intro decisions by item, parallel to `signals`.
        let mut intros_by_item: HashMap<ItemId, Interval> = HashMap::new();
        if let Some(outcome) = outcome {
            for (signal, intro) in signals.iter().zip(outcome.intros.iter()) {
                if let Some(intv) = intro {
                    intros_by_item.insert(signal.item_id.clone(), *intv);
                }
            }
        }
        // The single source of credits markers: audio, structural, or both.
        let mut credits_by_item: HashMap<ItemId, (Interval, CreditsMethod, f64)> = HashMap::new();
        for (item_id, intv, method, confidence) in credits {
            credits_by_item.insert(item_id.clone(), (*intv, *method, *confidence));
        }

        for item in items {
            let intro_markers: Vec<NewMarker> = match intros_by_item.get(&item.id) {
                Some(intv) => {
                    intro_found = true;
                    vec![detection_marker(MarkerKind::Intro, *intv, audio_confidence)]
                }
                None => Vec::new(),
            };
            media_marker::replace_kind(
                &self.write_actor,
                item.id.clone(),
                MarkerKind::Intro,
                MarkerSource::Detection,
                &intro_markers,
            )
            .await?;

            let credits_markers: Vec<NewMarker> = match credits_by_item.get(&item.id) {
                Some((intv, method, confidence)) => {
                    credits_found = true;
                    vec![match method {
                        CreditsMethod::Audio => {
                            detection_marker(MarkerKind::Credits, *intv, *confidence)
                        }
                        CreditsMethod::Structural => structural_marker(*intv, *confidence),
                        CreditsMethod::Fused => fused_marker(*intv, *confidence),
                    }]
                }
                None => Vec::new(),
            };
            media_marker::replace_kind(
                &self.write_actor,
                item.id.clone(),
                MarkerKind::Credits,
                MarkerSource::Detection,
                &credits_markers,
            )
            .await?;
        }
        self.upsert_analysis(
            season_id,
            show_id,
            AnalysisStatus::Completed,
            intro_found,
            credits_found,
            episode_count,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)] // status-row upsert: season identity + flags + policy fields
    async fn upsert_analysis(
        &self,
        season_id: &SeasonId,
        show_id: &crate::ShowId,
        status: AnalysisStatus,
        intro_found: bool,
        credits_found: bool,
        episode_count: i64,
        last_error: Option<String>,
    ) -> Result<(), MarkerServiceError> {
        let fingerprint = self.episode_set_fingerprint(season_id).await?;
        let now = crate::util::now_secs()?;
        let (tx, rx) = oneshot::channel();
        self.write_actor
            .send_low(
                mariner_db::write_actor::WriteCommand::UpsertMarkerAnalysis {
                    show_id: show_id.clone(),
                    season_id: season_id.clone(),
                    status,
                    episode_set_hash: fingerprint,
                    episode_count,
                    algorithm_version: self.algorithm_version,
                    intro_found,
                    credits_found,
                    last_error,
                    analyzed_at: Some(now),
                    attempt_count: AttemptCountOp::Reset,
                    now,
                    reply: tx,
                },
            )
            .await
            .map_err(|e| MarkerServiceError::Analysis(format!("write actor not running: {e}")))?;
        rx.await
            .map_err(|_| MarkerServiceError::Analysis("write actor stopped".into()))?
            .map_err(|e| MarkerServiceError::Analysis(e.to_string()))?;
        Ok(())
    }
}

/// Exponential backoff with a hard ceiling; `attempt_count` is the number of
/// prior failed attempts.
fn retry_allowed(
    attempt_count: i64,
    analyzed_at: Option<i64>,
    max_analysis_attempts: u32,
    analysis_backoff_base_seconds: u64,
    now: i64,
) -> bool {
    if attempt_count >= max_analysis_attempts as i64 {
        return false;
    }
    let Some(analyzed_at) = analyzed_at else {
        return true;
    };
    let backoff =
        (analysis_backoff_base_seconds as i64) * 2i64.pow((attempt_count - 1).max(0) as u32);
    now >= analyzed_at + backoff
}

/// The configured window for an episode of `duration` seconds: capped, then
/// proportional below 2× the cap, floored at 60 s. Always ≤ duration for
/// duration ≥ 60.
pub fn window_for(duration: f64, cap_seconds: u32, fraction: f64) -> u32 {
    let proportional = (duration * fraction).floor() as u32;
    cap_seconds
        .min(proportional.max(60))
        .min(duration.max(0.0) as u32)
}

/// The (intro, credits) pair, computed together so the ranges never overlap.
///
/// With independent 60 s floors, a 60–120 s episode extracted the same PCM twice
/// and the intro theme showed up as a credits run. Clamping each window to
/// ⌊duration/2⌋ shrinks both symmetrically — less audio, never wrong audio — and
/// is inert for duration ≥ 120 s.
pub fn window_pair(
    duration: f64,
    intro_cap_seconds: u32,
    intro_fraction: f64,
    credits_cap_seconds: u32,
    credits_fraction: f64,
) -> (u32, u32) {
    let max_each = (duration / 2.0).floor().max(0.0) as u32;
    let intro = window_for(duration, intro_cap_seconds, intro_fraction).min(max_each);
    let credits = window_for(duration, credits_cap_seconds, credits_fraction).min(max_each);
    (intro, credits)
}

fn detection_marker(kind: MarkerKind, interval: Interval, confidence: f64) -> NewMarker {
    NewMarker {
        kind,
        start_seconds: interval.start_seconds,
        end_seconds: Some(interval.end_seconds),
        source: MarkerSource::Detection,
        confidence: Some(confidence),
        derived_from_chapter_id: None,
        detection_method: Some(DetectionMethod::Audio),
    }
}

/// A structural-credits marker: black-frame evidence, provenance-tagged so
/// recall can be measured per method. Confidence is diagnostic only.
fn structural_marker(interval: Interval, confidence: f64) -> NewMarker {
    NewMarker {
        kind: MarkerKind::Credits,
        start_seconds: interval.start_seconds,
        end_seconds: Some(interval.end_seconds),
        source: MarkerSource::Detection,
        confidence: Some(confidence),
        derived_from_chapter_id: None,
        detection_method: Some(DetectionMethod::Structural),
    }
}

/// Which evidence produced an episode's credits decision. Diagnostic provenance
/// — never read by the player, the API DTO, or precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreditsMethod {
    /// Cross-episode audio consensus only.
    Audio,
    /// Structural black-frame only.
    Structural,
    /// Both signals fired and were combined.
    Fused,
}

#[derive(Debug, Clone, Copy)]
pub struct FusedCredits {
    pub interval: Interval,
    pub method: CreditsMethod,
    /// The stronger of the two signals' values; diagnostic only.
    pub confidence: f64,
}

/// Intervals within this gap are the same credits sequence; beyond it they are
/// different segments and the longer one wins.
pub const CREDITS_FUSION_GAP: f64 = 10.0;

/// Audio consensus can find only a *shared subset* of the credits, so neither
/// signal wins unconditionally — the better skip target covers more.
///
/// Overlapping or contiguous intervals (gap ≤ [`CREDITS_FUSION_GAP`]) union;
/// disjoint ones keep the longer interval; a single signal passes through.
pub fn fuse_credits(
    audio: Option<(Interval, f64)>,
    structural: Option<(Interval, f64)>,
) -> Option<FusedCredits> {
    match (audio, structural) {
        (None, None) => None,
        (Some((a, a_conf)), None) => Some(FusedCredits {
            interval: a,
            method: CreditsMethod::Audio,
            confidence: a_conf,
        }),
        (None, Some((s, s_conf))) => Some(FusedCredits {
            interval: s,
            method: CreditsMethod::Structural,
            confidence: s_conf,
        }),
        (Some((a, a_conf)), Some((s, s_conf))) => {
            let confidence = a_conf.max(s_conf);
            let gap = (s.start_seconds - a.end_seconds)
                .max(a.start_seconds - s.end_seconds)
                .max(0.0);
            if gap <= CREDITS_FUSION_GAP {
                let start = a.start_seconds.min(s.start_seconds);
                let end = a.end_seconds.max(s.end_seconds);
                let method = if start >= a.start_seconds && end <= a.end_seconds {
                    CreditsMethod::Audio // structural added nothing (subset)
                } else if start >= s.start_seconds && end <= s.end_seconds {
                    CreditsMethod::Structural // audio added nothing (subset)
                } else {
                    CreditsMethod::Fused
                };
                Some(FusedCredits {
                    interval: Interval {
                        start_seconds: start,
                        end_seconds: end,
                    },
                    method,
                    confidence,
                })
            } else {
                // Disjoint — the longer interval is the stronger claim.
                let a_len = a.end_seconds - a.start_seconds;
                let s_len = s.end_seconds - s.start_seconds;
                if a_len >= s_len {
                    Some(FusedCredits {
                        interval: a,
                        method: CreditsMethod::Audio,
                        confidence,
                    })
                } else {
                    Some(FusedCredits {
                        interval: s,
                        method: CreditsMethod::Structural,
                        confidence,
                    })
                }
            }
        }
    }
}

/// Both signals contributed, so the corpus pass can tell it apart from either
/// method alone.
fn fused_marker(interval: Interval, confidence: f64) -> NewMarker {
    NewMarker {
        kind: MarkerKind::Credits,
        start_seconds: interval.start_seconds,
        end_seconds: Some(interval.end_seconds),
        source: MarkerSource::Detection,
        confidence: Some(confidence),
        derived_from_chapter_id: None,
        detection_method: Some(DetectionMethod::Fused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Wire the real `marker_analysis` descriptor into a started queue; every
    /// service clone shares the queue slot.
    async fn with_queue(
        db: &crate::test_support::TestDb,
        svc: MarkerAnalysisService,
    ) -> (MarkerAnalysisService, QueueService) {
        let queue = crate::services::ops::jobs::start_test_queue(
            vec![crate::services::ops::jobs::scheduler::marker_analysis_job(
                svc.clone(),
            )],
            db,
        )
        .await;
        (svc.with_queue(queue.clone()), queue)
    }

    async fn wait_completed(
        db: &crate::test_support::TestDb,
        season: &SeasonId,
    ) -> Option<mariner_db::models::marker_analysis::MarkerAnalysis> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Ok(Some(row)) = find_by_season(&db.pool, season.clone()).await
                && row.status == AnalysisStatus::Completed
            {
                return Some(row);
            }
            if tokio::time::Instant::now() > deadline {
                return None;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    #[test]
    fn fuse_credits_rule() {
        // The fusion rule in isolation; single-signal cases pass through.
        let a = Interval {
            start_seconds: 100.0,
            end_seconds: 200.0,
        };
        let s = Interval {
            start_seconds: 300.0,
            end_seconds: 400.0,
        };
        assert!(fuse_credits(None, None).is_none());
        assert_eq!(
            fuse_credits(Some((a, 0.8)), None).unwrap().method,
            CreditsMethod::Audio
        );
        assert_eq!(
            fuse_credits(None, Some((s, 0.5))).unwrap().method,
            CreditsMethod::Structural
        );

        // Overlapping, structural ⊆ audio → audio wins unchanged.
        let inner = Interval {
            start_seconds: 120.0,
            end_seconds: 180.0,
        };
        let d = fuse_credits(Some((a, 0.8)), Some((inner, 0.5))).unwrap();
        assert_eq!(d.method, CreditsMethod::Audio);
        assert_eq!(d.interval.start_seconds, 100.0);
        assert_eq!(d.interval.end_seconds, 200.0);

        // Overlapping, audio ⊆ structural → structural wins unchanged.
        let d = fuse_credits(Some((inner, 0.8)), Some((a, 0.5))).unwrap();
        assert_eq!(d.method, CreditsMethod::Structural);
        assert_eq!(d.interval.start_seconds, 100.0);
        assert_eq!(d.interval.end_seconds, 200.0);

        // Contiguous (gap 0): union, tagged Fused.
        let tail = Interval {
            start_seconds: 200.0,
            end_seconds: 230.0,
        };
        let d = fuse_credits(Some((a, 0.8)), Some((tail, 0.5))).unwrap();
        assert_eq!(d.method, CreditsMethod::Fused);
        assert_eq!(d.interval.start_seconds, 100.0);
        assert_eq!(d.interval.end_seconds, 230.0);
        assert!(
            (d.confidence - 0.8).abs() < 1e-9,
            "confidence = max(0.8, 0.5)"
        );

        // Gap within tolerance (8 s) → still one sequence → union.
        let near = Interval {
            start_seconds: 208.0,
            end_seconds: 230.0,
        };
        let d = fuse_credits(Some((a, 0.8)), Some((near, 0.5))).unwrap();
        assert_eq!(d.method, CreditsMethod::Fused);
        assert_eq!(d.interval.start_seconds, 100.0);

        // Disjoint beyond the gap → the longer interval wins.
        let d = fuse_credits(Some((a, 0.8)), Some((s, 0.5))).unwrap(); // 100 s vs 100 s, tie → audio
        assert_eq!(d.method, CreditsMethod::Audio);
        let long_s = Interval {
            start_seconds: 300.0,
            end_seconds: 450.0,
        };
        let d = fuse_credits(Some((a, 0.8)), Some((long_s, 0.5))).unwrap(); // 100 s vs 150 s
        assert_eq!(d.method, CreditsMethod::Structural);
        assert_eq!(d.interval.start_seconds, 300.0);
    }

    #[test]
    fn retry_policy_ceiling_and_backoff() {
        // Hard ceiling: past max attempts → never retried.
        assert!(!retry_allowed(5, Some(100), 5, 3600, 10_000));
        assert!(!retry_allowed(9, Some(100), 5, 3600, 10_000));

        // Under the ceiling, backoff: 1h after the first failure, 2h after
        // the second, …
        assert!(!retry_allowed(1, Some(1_000), 5, 3600, 1_000 + 3599));
        assert!(retry_allowed(1, Some(1_000), 5, 3600, 1_000 + 3600));
        assert!(!retry_allowed(2, Some(1_000), 5, 3600, 1_000 + 7_200 - 1));
        assert!(retry_allowed(2, Some(1_000), 5, 3600, 1_000 + 7_200));

        // A failed row with no backoff anchor (crash before record) retries.
        assert!(retry_allowed(0, None, 5, 3600, 0));
    }

    /// A `MarkerAnalysis` row for predicate tests (fields are public).
    fn analysis_row(
        status: AnalysisStatus,
        hash: &str,
        version: i64,
        attempt_count: i64,
        analyzed_at: Option<i64>,
    ) -> MarkerAnalysis {
        MarkerAnalysis {
            show_id: crate::ShowId::new(),
            season_id: SeasonId::new(),
            status,
            episode_set_hash: hash.to_owned(),
            episode_count: 10,
            algorithm_version: version,
            intro_found: None,
            credits_found: None,
            last_error: None,
            attempt_count,
            analyzed_at,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[tokio::test]
    async fn freshness_predicate_follows_d10() {
        let db = crate::test_support::test_db().await;
        // Ceiling 5, backoff 3600 s. attempt_count 0 + no anchor → retry due.
        let svc = MarkerAnalysisService::new(
            db.pool.clone(),
            db.handle.clone(),
            1,
            AnalysisSettings {
                intro_window_seconds: 300,
                credits_window_seconds: 300,
                intro_window_fraction: 0.5,
                credits_window_fraction: 0.5,
                min_episodes_for_detection: 3,
                consensus_ratio: 0.6,
                fingerprint_tolerance: 8,
                min_season_coverage: 0.5,
                max_analysis_attempts: 5,
                analysis_backoff_base_seconds: 3600,
            },
            // The predicate under test is orthogonal to structural detection.
            StructuralConfig {
                auto_detect: false,
                ..StructuralConfig::default()
            },
        );

        // Completed + fresh hash/version → fresh (never re-analyzed).
        let row = analysis_row(AnalysisStatus::Completed, "h", 1, 0, None);
        assert!(svc.season_is_fresh(&row, "h"));
        // Completed + stale hash → not fresh (new evidence).
        assert!(!svc.season_is_fresh(&row, "h2"));
        // Completed + version bump → not fresh.
        assert!(!svc.season_is_fresh(
            &analysis_row(AnalysisStatus::Completed, "h", 0, 0, None),
            "h"
        ));

        // Pending → never fresh (crash recovery).
        assert!(!svc.season_is_fresh(&analysis_row(AnalysisStatus::Pending, "h", 1, 0, None), "h"));

        // Failed, under ceiling, backoff elapsed → NOT fresh (retry due).
        let row = analysis_row(AnalysisStatus::Failed, "h", 1, 1, Some(0));
        assert!(!svc.season_is_fresh(&row, "h"));
        // Failed past the ceiling → fresh (skip — surfaced via status route).
        let row = analysis_row(AnalysisStatus::Failed, "h", 1, 5, Some(0));
        assert!(svc.season_is_fresh(&row, "h"));
        // Failed + new evidence → never fresh (fingerprint change resets gate).
        let row = analysis_row(AnalysisStatus::Failed, "h", 1, 5, Some(0));
        assert!(!svc.season_is_fresh(&row, "h2"));
    }

    #[tokio::test]
    async fn maybe_enqueue_season_accepts_below_floor_seasons() {
        // A 2-episode season, below the audio floor of 3, must still be enqueued
        // because structural credits are meaningful there.
        let db = crate::test_support::test_db().await;
        let (_show, season, _ids) = seed_show_season_episodes(&db, 2).await;
        let runner = FakeRunner::default();
        let svc = structural_svc(
            &db,
            runner,
            None,
            // Audio consensus is skipped below the floor anyway; structural
            // is off here so the job just records a completed (empty) row.
            StructuralConfig {
                auto_detect: false,
                ..StructuralConfig::default()
            },
        );
        let (svc, _queue) = with_queue(&db, svc).await;

        assert!(
            svc.maybe_enqueue_season(season.clone()).await,
            "below-floor season must be accepted"
        );

        assert!(
            wait_completed(&db, &season).await.is_some(),
            "below-floor analysis should complete in the background"
        );
    }

    /// The queue's active-scoped dedupe key is the single-flight gate: a
    /// second trigger for a season already queued coalesces instead of
    /// piling up duplicate decodes, and the key frees on completion.
    #[tokio::test]
    async fn enqueue_dedups_an_active_season() {
        let db = crate::test_support::test_db().await;
        let (show_id, season, _ids) = seed_show_season_episodes(&db, 2).await;
        let svc = structural_svc(
            &db,
            FakeRunner::default(),
            None,
            StructuralConfig {
                auto_detect: false,
                ..StructuralConfig::default()
            },
        );
        let (svc, queue) = with_queue(&db, svc).await;
        // Park the kind so the first job stays queued and provably active.
        queue.set_politeness(Arc::new(|_job| true));

        assert!(svc.submit_season(&show_id, &season).await.expect("enqueue"));
        assert!(
            !svc.submit_season(&show_id, &season).await.expect("dedupe"),
            "an active season must coalesce, not enqueue twice"
        );
        let (rows, total) = queue
            .list(mariner_db::models::job::JobFilter {
                kind: Some(JOB_KIND.to_owned()),
                ..mariner_db::models::job::JobFilter::default()
            })
            .await
            .expect("list");
        assert_eq!(total, 1, "exactly one active job for the season");
        assert_eq!(rows.len(), 1);

        queue.set_politeness(Arc::new(|_job| false));
        assert!(
            wait_completed(&db, &season).await.is_some(),
            "analysis should complete once the gate lifts"
        );
    }

    #[tokio::test]
    async fn retry_enqueue_through_the_queue_preserves_attempt_count() {
        // A due retry with UNCHANGED evidence must preserve `attempt_count`, or
        // the count oscillates and the retry ceiling never engages.
        let db = crate::test_support::test_db().await;
        let (show_id, season, _ids) = seed_show_season_episodes(&db, 2).await;
        let svc = structural_svc(
            &db,
            FakeRunner::default(),
            None,
            StructuralConfig {
                auto_detect: false,
                ..StructuralConfig::default()
            },
        );
        // The season's real fingerprint — the row must carry it for the
        // enqueue to count as "unchanged evidence" (a retry, not a reset).
        let fingerprint = svc
            .episode_set_fingerprint(&season)
            .await
            .expect("fingerprint");
        let (svc, queue) = with_queue(&db, svc).await;

        // Drive the row to `failed` with attempt_count 2 via the repo API:
        // fresh run → fail (1) → retry → fail (2).
        for op in [
            mariner_db::models::AttemptCountOp::Reset,
            mariner_db::models::AttemptCountOp::Preserve,
        ] {
            mariner_db::models::marker_analysis::mark_pending(
                &db.handle,
                &show_id,
                season.clone(),
                2,
                fingerprint.clone(),
                1,
                op,
            )
            .await
            .expect("pending");
            mariner_db::models::marker_analysis::mark_failed(
                &db.handle,
                &show_id,
                season.clone(),
                fingerprint.clone(),
                1,
                2,
                "boom".into(),
            )
            .await
            .expect("failed");
        }
        // Backdate the failure so the backoff gate (base 3600 s) is open.
        db.handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::MarkerAnalysis,
                vec!["analyzed_at"],
                vec![mariner_db::write_actor::SqlValue::integer(0)],
                vec!["season_id"],
                vec![mariner_db::write_actor::SqlValue::text(season.as_str())],
            )
            .await
            .expect("backdate analyzed_at");
        let row = find_by_season(&db.pool, season.clone())
            .await
            .expect("find")
            .expect("row");
        assert_eq!(row.status, AnalysisStatus::Failed);
        assert_eq!(row.attempt_count, 2);

        // Re-enqueue with the kind parked (accepted but never runs) — the
        // attempt count must survive the enqueue and the row must be left
        // `pending`, not reset.
        queue.set_politeness(Arc::new(|_job| true));
        assert!(
            svc.maybe_enqueue_season(season.clone()).await,
            "failed row with due retry must be re-enqueued"
        );
        let row = find_by_season(&db.pool, season.clone())
            .await
            .expect("find")
            .expect("row");
        assert_eq!(row.status, AnalysisStatus::Pending);
        assert_eq!(
            row.attempt_count, 2,
            "unchanged-evidence re-enqueue must preserve the ceiling (H1)"
        );

        // Let the parked job run: the fake extraction degrades per-episode and
        // the season completes.
        queue.set_politeness(Arc::new(|_job| false));
        assert!(
            wait_completed(&db, &season).await.is_some(),
            "analysis should complete in the background"
        );
    }

    #[test]
    fn window_pair_never_overlaps_the_two_extraction_ranges() {
        // With independent 60 s floors, a 90 s episode extracted [0,60) as intro
        // and [30,90) as credits — the same PCM double-counted. The pair must keep
        // both ranges disjoint for EVERY duration.
        for duration in [60.0, 90.0, 119.0, 120.0, 200.0, 600.0, 5400.0] {
            let (intro, credits) = window_pair(duration, 300, 0.5, 300, 0.5);
            assert!(
                intro as f64 + credits as f64 <= duration,
                "d={duration}: intro {intro} + credits {credits} > duration — extraction ranges overlap"
            );
        }

        // The exact regression cases: unclamped, d=90 gives 60/60 (30 s overlap)
        // and d=60 gives identical windows (100% overlap).
        assert_eq!(window_pair(90.0, 300, 0.5, 300, 0.5), (45, 45));
        assert_eq!(window_pair(60.0, 300, 0.5, 300, 0.5), (30, 30));
        assert_eq!(window_pair(119.0, 300, 0.5, 300, 0.5), (59, 59));

        // Boundary and long-form: the clamp is inert once duration ≥ 120 s.
        assert_eq!(window_pair(120.0, 300, 0.5, 300, 0.5), (60, 60));
        assert_eq!(window_pair(200.0, 300, 0.5, 300, 0.5), (100, 100));
        assert_eq!(window_pair(5400.0, 300, 0.5, 300, 0.5), (300, 300));

        // Asymmetric caps/fractions still hold the invariant — at d=200 the
        // proportional path is above the floor, so both bind differently.
        let (i, c) = window_pair(200.0, 300, 0.4, 300, 0.35);
        assert_eq!((i, c), (80, 70));
        assert!(i as f64 + c as f64 <= 200.0);
    }

    #[test]
    fn window_for_scales_and_caps() {
        assert_eq!(window_for(5400.0, 300, 0.5), 300); // long → cap
        assert_eq!(window_for(200.0, 300, 0.5), 100); // short → proportional
        assert_eq!(window_for(90.0, 300, 0.5), 60); // floor
        assert_eq!(window_for(60.0, 300, 0.5), 60);
    }

    // ── Structural credits tests ──────────────────────────────────────────

    /// A canned runner: per-path black runs / silences; extract returns one second
    /// of silence, enough for a single fingerprint hash.
    #[derive(Clone, Default)]
    struct FakeRunner {
        /// path → black run (window-local); missing = none found.
        black: Arc<std::sync::Mutex<std::collections::HashMap<String, Option<BlackRun>>>>,
        /// path → silence start (window-local); missing = none.
        silence: Arc<std::sync::Mutex<std::collections::HashMap<String, Option<f64>>>>,
        /// paths whose blackdetect errors (the two-tier path).
        fail_black: Arc<std::sync::Mutex<HashSet<String>>>,
        /// (path, offset, window) per call — pins the position gate.
        black_calls: Arc<std::sync::Mutex<Vec<(String, f64, u32)>>>,
        /// (pic_th, refine_pic_th) per blackdetect call — pins the two-tier
        /// threshold wiring (phase-1 relaxed, refinement strict).
        thresholds: Arc<std::sync::Mutex<Vec<(f64, f64)>>>,
    }

    #[async_trait]
    impl MarkerAnalysisRunner for FakeRunner {
        async fn extract_window(
            &self,
            _path: &Path,
            _offset: f64,
            _window_seconds: u32,
            _audio_track: Option<i64>,
        ) -> Result<Vec<u8>, MarkerServiceError> {
            Ok(vec![0u8; 8000 * 2]) // 1 s of silence → one fingerprint hash
        }

        async fn detect_black_run(
            &self,
            path: &Path,
            offset: f64,
            window_seconds: u32,
            _scan_fps: f64,
            _min_run_seconds: f64,
            pic_th: f64,
            _pix_th: f64,
            refine_pic_th: f64,
        ) -> Result<Option<BlackRun>, MarkerServiceError> {
            let key = path.to_string_lossy().into_owned();
            self.black_calls
                .lock()
                .unwrap()
                .push((key.clone(), offset, window_seconds));
            self.thresholds
                .lock()
                .unwrap()
                .push((pic_th, refine_pic_th));
            if self.fail_black.lock().unwrap().contains(&key) {
                return Err(MarkerServiceError::Analysis("blackdetect boom".into()));
            }
            Ok(self.black.lock().unwrap().get(&key).cloned().flatten())
        }

        async fn detect_silence(
            &self,
            path: &Path,
            _offset: f64,
            _window_seconds: u32,
            _audio_track: Option<i64>,
        ) -> Result<Option<f64>, MarkerServiceError> {
            Ok(self
                .silence
                .lock()
                .unwrap()
                .get(&path.to_string_lossy().into_owned())
                .cloned()
                .flatten())
        }
    }

    /// A canned detector: returns the pre-set outcome regardless of input.
    struct CannedDetector {
        outcome: DetectionOutcome,
    }

    impl IntroCreditsDetector for CannedDetector {
        fn detect(&self, signals: &[EpisodeSignals]) -> DetectionOutcome {
            let mut o = self.outcome.clone();
            o.intros.resize(signals.len(), None);
            o.credits.resize(signals.len(), None);
            o
        }
    }

    async fn seed_show_season_episodes(
        db: &crate::test_support::TestDb,
        n: usize,
    ) -> (crate::ShowId, SeasonId, Vec<ItemId>) {
        use crate::test_support::{now_secs, seed_library};
        use mariner_db::models::library::LibraryType;
        use mariner_db::models::media_item::{self, NewMediaItem};
        use mariner_db::models::{tv_season, tv_show};
        use mariner_media::probe::ProbedTechnicalInfo;

        let lib = seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
        db.handle
            .scaffold_tv_hierarchy(
                lib.id.clone(),
                vec![(
                    "Structural Show".to_string(),
                    1,
                    "Structural Show".to_string(),
                )],
            )
            .await
            .expect("scaffold show + season");
        let show = tv_show::find_by_library_id(&db.pool, lib.id.clone())
            .await
            .expect("find shows")
            .into_iter()
            .next()
            .expect("one show");
        let season = tv_season::find_by_show_id(&db.pool, show.id.clone())
            .await
            .expect("find seasons")
            .into_iter()
            .next()
            .expect("one season");
        let t = now_secs();
        let mut ids = Vec::new();
        for ep in 1..=n {
            let item = media_item::insert(
                &db.handle,
                &NewMediaItem::builder()
                    .library_id(lib.id.clone())
                    .path(format!("/tv/s{ep}.mkv"))
                    .size(1_000)
                    .mtime(t)
                    .season_id(Some(season.id.clone()))
                    .episode_number(Some(ep as i64))
                    .album_id(None)
                    .track_number(None)
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .expect("valid NewMediaItem"),
            )
            .await
            .expect("insert episode");
            technical_info::store_probe_result(
                &db.pool,
                &db.handle,
                item.id.clone(),
                &ProbedTechnicalInfo {
                    container: Some("matroska".to_owned()),
                    duration_seconds: Some(2400.0),
                    ..ProbedTechnicalInfo::default()
                },
            )
            .await
            .expect("probe episode");
            ids.push(item.id);
        }
        (show.id, season.id, ids)
    }

    fn structural_svc(
        db: &crate::test_support::TestDb,
        runner: FakeRunner,
        detector: Option<Arc<dyn IntroCreditsDetector>>,
        structural: StructuralConfig,
    ) -> MarkerAnalysisService {
        let mut svc = MarkerAnalysisService::new(
            db.pool.clone(),
            db.handle.clone(),
            1,
            AnalysisSettings {
                intro_window_seconds: 300,
                credits_window_seconds: 300,
                intro_window_fraction: 0.5,
                credits_window_fraction: 0.5,
                min_episodes_for_detection: 3,
                consensus_ratio: 0.6,
                fingerprint_tolerance: 8,
                min_season_coverage: 0.5,
                max_analysis_attempts: 5,
                analysis_backoff_base_seconds: 3600,
            },
            structural,
        )
        .with_runner(Arc::new(runner));
        if let Some(d) = detector {
            svc = svc.with_detector(d);
        }
        svc
    }

    async fn credits_of(db: &crate::test_support::TestDb, item_id: &ItemId) -> Vec<MediaMarker> {
        mariner_db::models::media_marker::find_by_item(&db.pool, item_id.clone())
            .await
            .expect("find markers")
            .into_iter()
            .filter(|m| m.kind == MarkerKind::Credits)
            .collect()
    }

    #[tokio::test]
    async fn structural_credits_cover_below_floor_seasons_and_tag_provenance() {
        // A 2-episode season still gets structural credits, the scan is anchored
        // at the credits window (offset = duration − window), and provenance is
        // tagged.
        let db = crate::test_support::test_db().await;
        let (_show, season, ids) = seed_show_season_episodes(&db, 2).await;
        let runner = FakeRunner::default();
        runner.black.lock().unwrap().insert(
            "/tv/s1.mkv".into(),
            Some(BlackRun {
                start_seconds: 240.0,
                end_seconds: 280.0,
            }),
        );
        runner.black.lock().unwrap().insert(
            "/tv/s2.mkv".into(),
            Some(BlackRun {
                start_seconds: 242.0,
                end_seconds: 278.0,
            }),
        );
        let svc = structural_svc(&db, runner, None, StructuralConfig::default());
        svc.analyze_season(&season).await.expect("analyze");

        // Content-time mapping: window [2100, 2400) (2400 s − 300 s window),
        // silence absent → runs map to [2100 + start, 2100 + end). The runs
        // end within the 120 s end-anchor (2400 − 2380 = 20 s ≤ 120).
        assert_eq!(credits_of(&db, &ids[0]).await[0].start_seconds, 2340.0);
        assert_eq!(credits_of(&db, &ids[0]).await[0].end_seconds, Some(2380.0));
        for id in &ids {
            let credits = credits_of(&db, id).await;
            assert_eq!(credits.len(), 1, "one credits marker per episode");
            assert_eq!(credits[0].source, MarkerSource::Detection);
            assert_eq!(
                credits[0].detection_method,
                Some(DetectionMethod::Structural)
            );
        }
    }

    #[tokio::test]
    async fn analyze_season_batches_technical_info_and_skips_unprobed_episode() {
        // An episode with no probe row is absent from the batch read and must
        // simply not vote, never fail the season.
        use crate::test_support::now_secs;
        use mariner_db::models::media_item::{self, NewMediaItem};

        let db = crate::test_support::test_db().await;
        let (_show, season, ids) = seed_show_season_episodes(&db, 2).await;

        // Same season, never probed: no media_technical_info row.
        let probed = media_item::find_by_id(&db.pool, ids[0].clone())
            .await
            .expect("find probed item");
        let t = now_secs();
        let unprobed = media_item::insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(probed.library_id.clone())
                .path("/tv/s3-unprobed.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(Some(season.clone()))
                .episode_number(Some(3))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert unprobed episode")
        .id;

        let runner = FakeRunner::default();
        for path in ["/tv/s1.mkv", "/tv/s2.mkv"] {
            runner.black.lock().unwrap().insert(
                path.into(),
                Some(BlackRun {
                    start_seconds: 240.0,
                    end_seconds: 280.0,
                }),
            );
        }
        let svc = structural_svc(&db, runner, None, StructuralConfig::default());

        // The fingerprint covers every episode; the unprobed one contributes
        // duration 0.0 and the hash is stable across repeated reads.
        let fingerprint = svc
            .episode_set_fingerprint(&season)
            .await
            .expect("fingerprint");
        assert_eq!(
            fingerprint,
            svc.episode_set_fingerprint(&season)
                .await
                .expect("fingerprint")
        );

        svc.analyze_season(&season)
            .await
            .expect("analyze with an unprobed episode");

        for id in &ids {
            assert_eq!(
                credits_of(&db, id).await.len(),
                1,
                "probed episodes still vote"
            );
        }
        assert!(
            credits_of(&db, &unprobed).await.is_empty(),
            "an unprobed episode is skipped, not an error"
        );
    }

    #[tokio::test]
    async fn structural_two_tier_thresholds_reach_the_runner() {
        // The runner must receive the config's phase-1 and refine thresholds, never
        // hardcoded values, so a future discriminator can relax phase 1 alone.
        let db = crate::test_support::test_db().await;
        let (_show, season, _ids) = seed_show_season_episodes(&db, 2).await;
        let runner = FakeRunner::default();
        let config = StructuralConfig::default();
        let svc = structural_svc(&db, runner.clone(), None, config);
        svc.analyze_season(&season).await.expect("analyze");

        let thresholds = runner.thresholds.lock().unwrap().clone();
        assert_eq!(thresholds.len(), 2, "one blackdetect call per episode");
        for (pic_th, refine_pic_th) in &thresholds {
            assert!(
                (*pic_th - config.blackdetect_pic_th).abs() < 1e-9
                    && (*refine_pic_th - config.blackdetect_refine_pic_th).abs() < 1e-9,
                "runner must receive the config thresholds — got ({pic_th}, {refine_pic_th})"
            );
        }
    }

    #[test]
    fn structural_config_exposes_distinct_thresholds() {
        // Phase 1 and the start-refinement chain are SEPARATE config values, so
        // relaxing one never silently relaxes the other. Both default to 0.90.
        let c = StructuralConfig::default();
        assert!((c.blackdetect_pic_th - 0.90).abs() < 1e-9);
        assert!((c.blackdetect_refine_pic_th - 0.90).abs() < 1e-9);
    }

    #[tokio::test]
    async fn credits_fusion_disjoint_longer_wins() {
        // Episode 2 has audio credits [2000, 2100] (100 s) and a structural run
        // [2340, 2380] (40 s) — disjoint beyond the 10 s gap, so audio wins.
        // Episodes 1 and 3 have no audio → structural-only markers.
        let db = crate::test_support::test_db().await;
        let (_show, season, ids) = seed_show_season_episodes(&db, 3).await;
        let outcome = DetectionOutcome {
            credits: vec![
                None,
                Some(Interval {
                    start_seconds: 2000.0,
                    end_seconds: 2100.0,
                }),
                None,
            ],
            confidence: 0.9,
            ..DetectionOutcome::default()
        };
        let runner = FakeRunner::default();
        for p in ["/tv/s1.mkv", "/tv/s2.mkv", "/tv/s3.mkv"] {
            runner.black.lock().unwrap().insert(
                p.into(),
                Some(BlackRun {
                    start_seconds: 240.0,
                    end_seconds: 280.0,
                }),
            );
        }
        let svc = structural_svc(
            &db,
            runner,
            Some(Arc::new(CannedDetector { outcome })),
            StructuralConfig::default(),
        );
        svc.analyze_season(&season).await.expect("analyze");

        // Episode 2 (index 1): audio is longer and disjoint → Audio wins.
        let credits = credits_of(&db, &ids[1]).await;
        assert_eq!(credits.len(), 1);
        assert_eq!(credits[0].detection_method, Some(DetectionMethod::Audio));
        assert_eq!(credits[0].start_seconds, 2000.0);
        assert_eq!(credits[0].end_seconds, Some(2100.0));
        // Episodes 1 and 3 (indices 0, 2) got structural-only markers.
        for i in [0usize, 2] {
            let c = credits_of(&db, &ids[i]).await;
            assert_eq!(c.len(), 1);
            assert_eq!(c[0].detection_method, Some(DetectionMethod::Structural));
        }
    }

    #[tokio::test]
    async fn credits_fusion_contiguous_union_writes_fused_marker() {
        // The color-card shape: audio finds the shared tail [2320, 2380]
        // while structural finds the fuller credits [2280, 2320] — contiguous
        // (gap 0) and end-anchored (2400 − 2320 = 80 s ≤ 120), so the fusion
        // writes ONE union marker [2280, 2380] tagged Fused. The old
        // audio-first ordering would have kept only the tail.
        let db = crate::test_support::test_db().await;
        let (_show, season, ids) = seed_show_season_episodes(&db, 3).await;
        let outcome = DetectionOutcome {
            credits: vec![
                None,
                Some(Interval {
                    start_seconds: 2320.0,
                    end_seconds: 2380.0,
                }),
                None,
            ],
            confidence: 0.9,
            ..DetectionOutcome::default()
        };
        let runner = FakeRunner::default();
        // Episode 2's structural run [180, 220] window-local → [2280, 2320]
        // content time (offset 2100); episodes 1 and 3 keep the far run.
        runner.black.lock().unwrap().insert(
            "/tv/s1.mkv".into(),
            Some(BlackRun {
                start_seconds: 240.0,
                end_seconds: 280.0,
            }),
        );
        runner.black.lock().unwrap().insert(
            "/tv/s2.mkv".into(),
            Some(BlackRun {
                start_seconds: 180.0,
                end_seconds: 220.0,
            }),
        );
        runner.black.lock().unwrap().insert(
            "/tv/s3.mkv".into(),
            Some(BlackRun {
                start_seconds: 240.0,
                end_seconds: 280.0,
            }),
        );
        let svc = structural_svc(
            &db,
            runner,
            Some(Arc::new(CannedDetector { outcome })),
            StructuralConfig::default(),
        );
        svc.analyze_season(&season).await.expect("analyze");

        let credits = credits_of(&db, &ids[1]).await;
        assert_eq!(credits.len(), 1, "one fused marker, not two");
        assert_eq!(credits[0].detection_method, Some(DetectionMethod::Fused));
        assert_eq!(credits[0].start_seconds, 2280.0);
        assert_eq!(credits[0].end_seconds, Some(2380.0));
        for i in [0usize, 2] {
            let c = credits_of(&db, &ids[i]).await;
            assert_eq!(c.len(), 1);
            assert_eq!(c[0].detection_method, Some(DetectionMethod::Structural));
        }
    }

    #[tokio::test]
    async fn structural_scan_is_anchored_to_the_credits_window() {
        // The pass runs only on the credits window, so a mid-episode narrative
        // fade never enters the scan.
        let db = crate::test_support::test_db().await;
        let (_show, season, _ids) = seed_show_season_episodes(&db, 2).await;
        let runner = FakeRunner::default();
        runner.black.lock().unwrap().insert(
            "/tv/s1.mkv".into(),
            Some(BlackRun {
                start_seconds: 5.0,
                end_seconds: 20.0,
            }),
        );
        runner.black.lock().unwrap().insert(
            "/tv/s2.mkv".into(),
            Some(BlackRun {
                start_seconds: 5.0,
                end_seconds: 20.0,
            }),
        );
        let svc = structural_svc(&db, runner.clone(), None, StructuralConfig::default());
        svc.analyze_season(&season).await.expect("analyze");

        let calls = runner.black_calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        for (path, offset, window) in calls.iter() {
            assert_eq!(
                *offset, 2100.0,
                "{path}: offset = duration − credits_window"
            );
            assert_eq!(*window, 300, "{path}: window = credits window");
        }
    }

    #[tokio::test]
    async fn structural_failure_does_not_fail_the_season() {
        // One episode's blackdetect error leaves only that episode without a
        // structural marker.
        let db = crate::test_support::test_db().await;
        let (_show, season, ids) = seed_show_season_episodes(&db, 2).await;
        let runner = FakeRunner::default();
        runner
            .fail_black
            .lock()
            .unwrap()
            .insert("/tv/s1.mkv".into());
        runner.black.lock().unwrap().insert(
            "/tv/s2.mkv".into(),
            Some(BlackRun {
                start_seconds: 240.0,
                end_seconds: 280.0,
            }),
        );
        let svc = structural_svc(&db, runner, None, StructuralConfig::default());
        svc.analyze_season(&season)
            .await
            .expect("analyze still succeeds");

        assert!(
            credits_of(&db, &ids[0]).await.is_empty(),
            "failed episode: no marker"
        );
        assert_eq!(credits_of(&db, &ids[1]).await.len(), 1);
    }

    #[tokio::test]
    async fn structural_silence_hint_narrows_the_scan_start() {
        // A quiet beat narrows where we look: the black run maps relative to the
        // silence start.
        let db = crate::test_support::test_db().await;
        let (_show, season, ids) = seed_show_season_episodes(&db, 2).await;
        let runner = FakeRunner::default();
        runner
            .silence
            .lock()
            .unwrap()
            .insert("/tv/s1.mkv".into(), Some(200.0));
        runner
            .silence
            .lock()
            .unwrap()
            .insert("/tv/s2.mkv".into(), Some(205.0));
        runner.black.lock().unwrap().insert(
            "/tv/s1.mkv".into(),
            Some(BlackRun {
                start_seconds: 10.0,
                end_seconds: 50.0,
            }),
        );
        runner.black.lock().unwrap().insert(
            "/tv/s2.mkv".into(),
            Some(BlackRun {
                start_seconds: 8.0,
                end_seconds: 40.0,
            }),
        );
        let svc = structural_svc(
            &db,
            runner,
            None,
            StructuralConfig {
                use_silence_hint: true, // exercised explicitly (default off)
                ..StructuralConfig::default()
            },
        );
        svc.analyze_season(&season).await.expect("analyze");

        // s1: content = 2100 + 200 + [10, 50] = [2310, 2350).
        let c1 = credits_of(&db, &ids[0]).await;
        assert_eq!(c1[0].start_seconds, 2310.0);
        assert_eq!(c1[0].end_seconds, Some(2350.0));
        // s2: content = 2100 + 205 + [8, 40] = [2313, 2345).
        let c2 = credits_of(&db, &ids[1]).await;
        assert_eq!(c2[0].start_seconds, 2313.0);
        assert_eq!(c2[0].end_seconds, Some(2345.0));
    }

    #[tokio::test]
    async fn structural_end_anchor_rejects_runs_far_from_end() {
        // A real episode case: a 40 s black run is long enough to pass the
        // length gate but sits deep inside the credits window (2400 − 2150 =
        // 250 s from EOF > the 120 s anchor) — no marker. The end-anchor, not
        // the length gate, is the real FP discriminator.
        let db = crate::test_support::test_db().await;
        let (_show, season, ids) = seed_show_season_episodes(&db, 2).await;
        let runner = FakeRunner::default();
        runner.black.lock().unwrap().insert(
            "/tv/s1.mkv".into(),
            Some(BlackRun {
                start_seconds: 10.0,
                end_seconds: 50.0,
            }),
        );
        runner.black.lock().unwrap().insert(
            "/tv/s2.mkv".into(),
            Some(BlackRun {
                start_seconds: 10.0,
                end_seconds: 50.0,
            }),
        );
        let svc = structural_svc(&db, runner, None, StructuralConfig::default());
        svc.analyze_season(&season).await.expect("analyze");

        assert!(
            credits_of(&db, &ids[0]).await.is_empty(),
            "run 250 s from EOF: rejected by the end-anchor"
        );
        assert!(credits_of(&db, &ids[1]).await.is_empty());
    }
}
