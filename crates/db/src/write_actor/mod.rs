//! Single-writer architecture for SQLite: every write in the application goes
//! through exactly one serial writer, and nothing else opens a write transaction.

use crate::models::{
    CompletionUpdate, LibraryType, MarkerKind, MarkerSource, ModelError, NewMarker, PlaybackState,
    UpsertPlaybackState,
    album::{self, NewAlbum},
    artist::{self, Artist},
    duplicate_resolution::DuplicateAction,
    marker_analysis::{AnalysisStatus, AttemptCountOp},
    media_item::{
        InsertedMediaItem, NewMediaItem, NewScanCollision, RelinkMediaItem, ScanItemUpdate,
    },
    metadata_refresh_state::RefreshEntityType,
    profile::NewProfile,
    tv_season::{self, TvSeason},
    tv_show::{self, TvShow},
    user::NewUser,
};
use crate::{
    AlbumId, ArtistId, CompanyId, DeviceId, DuplicateResolutionId, GenreId, ImageId, ItemId,
    LibraryId, MediaAudioTrackId, MediaItemCastId, MediaItemCompanyId, MediaItemCrewId,
    MediaItemGenreId, MediaMarkerId, MediaMetadataId, MediaTechnicalInfoId, PersonId,
    PlaybackStateId, ProfileId, ProviderIdRowId, SeasonId, ShowId, SubtitleId, TrailerId, UserId,
};
use futures_util::FutureExt;
use mariner_types::ParsedFilename;
use mariner_types::ProbedTechnicalInfo;
use mariner_types::ProfileKind;
use mariner_types::probe::classify_chapter;
use mariner_types::providers::{
    ProviderCastMember, ProviderCompany, ProviderCrewMember, ProviderEpisode, ProviderGenre,
    ProviderImage, ProviderMetadata, ProviderRemoteId, ProviderTrailer, ProviderTranslation,
};
use sqlx::ConnectOptions;
use sqlx::SqliteConnection;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// `(name, provider_id, image_url, remote_ids)` — the fields id-reconciliation needs.
type PersonMember<'a> = (
    &'a str,
    Option<&'a str>,
    Option<&'a str>,
    &'a [ProviderRemoteId],
);
/// `(name, provider_id, remote_ids, canonical_key_hint)`.
type GenreMember<'a> = (
    &'a str,
    Option<&'a str>,
    &'a [ProviderRemoteId],
    Option<&'a str>,
);
/// `(name, provider_id, slug)`.
type CompanyMember<'a> = (&'a str, Option<&'a str>, Option<&'a str>);

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum WriteError {
    #[error(transparent)]
    Repository(#[from] ModelError),

    /// Unrecoverable: the actor stops serving after this.
    #[error("database connection error: {0}")]
    Connection(#[from] sqlx::Error),

    /// A command panicked; only that command's savepoint was rolled back.
    #[error("write actor panicked while processing a command")]
    ActorPanicked,

    #[error("write actor is not running")]
    NotRunning,

    #[error("write actor command timed out")]
    TimedOut,

    #[error("invalid write command: {0}")]
    InvalidCommand(String),

    #[error("foreign key enforcement is disabled on the writer connection")]
    ForeignKeysDisabled,
}

impl From<mariner_types::TypeError> for WriteError {
    fn from(err: mariner_types::TypeError) -> Self {
        WriteError::Repository(ModelError::from(err))
    }
}

impl From<WriteError> for ModelError {
    fn from(err: WriteError) -> Self {
        if matches!(&err, WriteError::NotRunning | WriteError::TimedOut) {
            return ModelError::WriteUnavailable(err.to_string());
        }
        match err {
            WriteError::Repository(inner) => inner,
            other => ModelError::DatabaseError(other.to_string()),
        }
    }
}

impl WriteError {
    pub fn is_unique_violation(&self) -> bool {
        match self {
            WriteError::Connection(sqlx::Error::Database(db)) => {
                db.kind() == sqlx::error::ErrorKind::UniqueViolation
            }
            _ => false,
        }
    }
}

/// Priority lane for a write command.
///
/// The actor drains `High` before `Low`, so a user-initiated write never queues
/// behind a library-wide background scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritePriority {
    High,
    Low,
}

/// Passive liveness state shared by the writer task and readiness probes.
#[derive(Clone, Debug)]
pub struct WriteHealth {
    healthy: Arc<AtomicBool>,
}

impl WriteHealth {
    /// A health handle that starts healthy (used by the actor and test states
    /// that have no writer configured).
    pub fn initial() -> Self {
        Self {
            healthy: Arc::new(AtomicBool::new(true)),
        }
    }

    /// Fail-closed initial state for application state that has not wired a
    /// writer yet.
    pub fn unhealthy() -> Self {
        Self {
            healthy: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }

    fn mark_unhealthy(&self) {
        self.healthy.store(false, Ordering::Release);
    }
}

/// Default per-command bound; overridden by `[database] command_timeout_seconds`.
pub const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

/// Number of episodes written by one [`WriteCommand::EnrichShowEpisodes`]
/// chunk. This is a work-budget heuristic chosen so ordinary shows stay well
/// inside the default 30-second command timeout and high-priority writes get a
/// turn between chunks; it is not a guarantee for arbitrary metadata payloads
/// or a user-configured timeout.
pub const SHOW_ENRICH_CHUNK_EPISODES: usize = 20;

/// A provider episode within a show-enrichment chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShowEpisodeRef {
    pub season_index: usize,
    pub episode_index: usize,
}

/// File ownership inspected outside the writer. Compare the same file and
/// coordinates inside its transaction before applying a provider snapshot.
#[derive(Clone, Debug)]
pub struct CheckedEpisode {
    pub path: String,
    pub season_id: Option<crate::SeasonId>,
    pub number: Option<i64>,
    pub protected: bool,
}

pub type CheckedEpisodes = std::collections::HashMap<ItemId, CheckedEpisode>;

/// A handle to the WriteActor — used by callers to send write commands.
///
/// Both lanes are bounded and producers await the send, so a scan burst applies
/// backpressure instead of growing memory without bound.
#[derive(Clone, Debug)]
pub struct WriteActorHandle {
    matches: match_ticket::ActiveMatches,
    high_prio: mpsc::Sender<WriteCommand>,
    low_prio: mpsc::Sender<WriteCommand>,
    shutdown: CancellationToken,
    health: WriteHealth,
}

const HIGH_PRIORITY_CAPACITY: usize = 1_024;
const LOW_PRIORITY_CAPACITY: usize = 8_192;

impl WriteActorHandle {
    /// Reserve every slot without scheduling filler writes. Dropping the
    /// reservation restores the lane so tests can drain any admitted work.
    #[cfg(any(test, feature = "test-utils"))]
    pub async fn reserve_low_lane(&self) -> impl Drop + '_ {
        self.low_prio
            .reserve_many(self.low_prio.max_capacity())
            .await
            .unwrap_or_else(|_| unreachable!("test writer stopped before reservation"))
    }

    #[cfg(any(test, feature = "test-utils"))]
    pub fn queued_low_writes(&self) -> usize {
        self.low_prio.max_capacity() - self.low_prio.capacity()
    }

    pub async fn send_high(&self, cmd: WriteCommand) -> Result<(), WriteError> {
        tokio::select! {
            biased;
            _ = self.shutdown.cancelled() => Err(WriteError::NotRunning),
            result = self.high_prio.send(cmd) => result.map_err(|_| WriteError::NotRunning),
        }
    }

    pub async fn send_low(&self, cmd: WriteCommand) -> Result<(), WriteError> {
        tokio::select! {
            biased;
            _ = self.shutdown.cancelled() => Err(WriteError::NotRunning),
            result = self.low_prio.send(cmd) => result.map_err(|_| WriteError::NotRunning),
        }
    }

    /// Stop accepting new writes; queued commands still drain, and later sends
    /// fail with [`WriteError::NotRunning`].
    pub fn shutdown(&self) {
        self.shutdown.cancel();
    }

    /// Passive liveness state for readiness probes.
    pub fn health(&self) -> WriteHealth {
        self.health.clone()
    }

    /// Send a GenericInsert and await the result. Returns the number of rows affected.
    pub async fn insert(
        &self,
        priority: WritePriority,
        table: TableName,
        columns: Vec<&'static str>,
        values: Vec<SqlValue>,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        let cmd = WriteCommand::GenericInsert {
            table,
            columns,
            values,
            reply: tx,
        };
        match priority {
            WritePriority::High => self.send_high(cmd).await?,
            WritePriority::Low => self.send_low(cmd).await?,
        }
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    pub async fn update(
        &self,
        priority: WritePriority,
        table: TableName,
        set_columns: Vec<&'static str>,
        set_values: Vec<SqlValue>,
        filter_columns: Vec<&'static str>,
        filter_values: Vec<SqlValue>,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        let cmd = WriteCommand::GenericUpdate {
            table,
            set_columns,
            set_values,
            filter_columns,
            filter_values,
            reply: tx,
        };
        match priority {
            WritePriority::High => self.send_high(cmd).await?,
            WritePriority::Low => self.send_low(cmd).await?,
        }
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    pub async fn delete(
        &self,
        priority: WritePriority,
        table: TableName,
        filter_columns: Vec<&'static str>,
        filter_values: Vec<SqlValue>,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        let cmd = WriteCommand::GenericDelete {
            table,
            filter_columns,
            filter_values,
            reply: tx,
        };
        match priority {
            WritePriority::High => self.send_high(cmd).await?,
            WritePriority::Low => self.send_low(cmd).await?,
        }
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    pub async fn upsert(
        &self,
        priority: WritePriority,
        table: TableName,
        columns: Vec<&'static str>,
        values: Vec<SqlValue>,
        conflict_columns: Vec<&'static str>,
        update_columns: Vec<&'static str>,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        let cmd = WriteCommand::GenericUpsert {
            table,
            columns,
            values,
            conflict_columns,
            update_columns,
            reply: tx,
        };
        match priority {
            WritePriority::High => self.send_high(cmd).await?,
            WritePriority::Low => self.send_low(cmd).await?,
        }
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    /// Upsert a filename-title fallback row without ever overwriting a verified
    /// metadata row. Returns the rows written (0 means the existing row was
    /// preserved).
    pub async fn upsert_fallback_title(
        &self,
        item_id: ItemId,
        title: String,
        needs_review: bool,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::UpsertFallbackTitle {
            item_id,
            title,
            needs_review,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    pub async fn delete_item(&self, item_id: ItemId) -> Result<(), WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_high(WriteCommand::DeleteItem { item_id, reply: tx })
            .await?;
        rx.await.map_err(|_| WriteError::NotRunning)??;
        Ok(())
    }

    /// Delete duplicate members and record their resolution in one savepoint, so
    /// the DB can never show members removed without a resolution.
    pub async fn resolve_duplicates(
        &self,
        request: ResolveDuplicatesWrite,
    ) -> Result<(), WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_high(WriteCommand::ResolveDuplicates { request, reply: tx })
            .await?;
        rx.await.map_err(|_| WriteError::NotRunning)??;
        Ok(())
    }

    /// Background housekeeping, so it uses the low-priority lane.
    pub async fn prune_task_runs(&self, task_id: String, keep: i64) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::PruneTaskRuns {
            task_id,
            keep,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    /// Clear the parked reason on every queued job of one kind in one statement.
    pub async fn clear_waiting_reason(&self, kind: String, now: i64) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::ClearWaitingReason {
            kind,
            now,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    pub async fn prune_jobs_before(&self, before: i64, limit: i64) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::PruneJobsBefore {
            before,
            limit,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    pub async fn prune_job_runs(&self, job_id: String, keep: i64) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::PruneJobRuns {
            job_id,
            keep,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    /// Returns the `(title, season) → SeasonId` map; background scan work, so it
    /// uses `send_low`.
    pub async fn scaffold_tv_hierarchy(
        &self,
        library_id: LibraryId,
        entries: Vec<(String, i64, String)>,
    ) -> Result<ScaffoldMap, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::ScaffoldTvHierarchy {
            library_id,
            entries,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    /// Persist a show and its episode subtree in bounded low-priority chunks.
    /// Each chunk is its own transaction and is yielded from the actor as an
    /// exclusive background phase, so user-facing writes run between chunks
    /// instead of waiting for the whole show to finish.
    pub async fn enrich_show_full(
        &self,
        show_id: ShowId,
        library_id: LibraryId,
        metadata: ProviderMetadata,
        refresh: bool,
    ) -> Result<EnrichShowFullResult, WriteError> {
        self.enrich_checked_show(show_id, library_id, metadata, refresh, None)
            .await
    }

    pub async fn enrich_checked_show(
        &self,
        show_id: ShowId,
        library_id: LibraryId,
        metadata: ProviderMetadata,
        refresh: bool,
        checked: Option<CheckedEpisodes>,
    ) -> Result<EnrichShowFullResult, WriteError> {
        let checked = checked.map(Arc::new);
        let metadata = Arc::new(metadata);
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::EnrichShowStart {
            show_id: show_id.clone(),
            metadata: Arc::clone(&metadata),
            refresh,
            reply: tx,
        })
        .await?;
        let mut result = rx.await.map_err(|_| WriteError::NotRunning)??;
        if result.shows_updated == 0 {
            return Ok(result);
        }

        let mut chunk = Vec::with_capacity(SHOW_ENRICH_CHUNK_EPISODES);
        for (season_index, season) in metadata.seasons.iter().enumerate() {
            for episode_index in 0..season.episodes.len() {
                chunk.push(ShowEpisodeRef {
                    season_index,
                    episode_index,
                });
                if chunk.len() == SHOW_ENRICH_CHUNK_EPISODES {
                    result.episodes_written += self
                        .write_show_episode_chunk(
                            &show_id,
                            &library_id,
                            &metadata,
                            std::mem::take(&mut chunk),
                            refresh,
                            checked.as_ref().map(Arc::clone),
                        )
                        .await?;
                }
            }
        }
        if !chunk.is_empty() {
            result.episodes_written += self
                .write_show_episode_chunk(&show_id, &library_id, &metadata, chunk, refresh, checked)
                .await?;
        }
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::EnrichShowFinish {
            show_id,
            library_id,
            metadata,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| WriteError::NotRunning)??;
        Ok(result)
    }

    async fn write_show_episode_chunk(
        &self,
        show_id: &ShowId,
        library_id: &LibraryId,
        metadata: &Arc<ProviderMetadata>,
        episodes: Vec<ShowEpisodeRef>,
        refresh: bool,
        checked: Option<Arc<CheckedEpisodes>>,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::EnrichShowEpisodes {
            show_id: show_id.clone(),
            library_id: library_id.clone(),
            metadata: Arc::clone(metadata),
            episodes,
            refresh,
            checked,
            reply: tx,
        })
        .await?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }
}

/// Delete-members + record-resolution is one command because it is one
/// savepoint.
#[derive(Debug)]
pub struct ResolveDuplicatesWrite {
    pub id: DuplicateResolutionId,
    pub group_key: String,
    pub action: DuplicateAction,
    pub item_ids: Vec<ItemId>,
    pub resolved_by: Option<String>,
    pub resolved_at: i64,
}

/// Every write intent in the application.
#[allow(clippy::large_enum_variant)]
pub enum WriteCommand {
    MaterializeArtwork {
        table: TableName,
        subject_id: String,
        image_id: ImageId,
        kind: String,
        url: String,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    ReplaceShowMatch {
        lease: MatchLease,
        show_id: ShowId,
        library_id: LibraryId,
        metadata: ProviderMetadata,
        checked: CheckedEpisodes,
        reply: oneshot::Sender<Result<EnrichShowFullResult, WriteError>>,
    },
    ReplaceItemMatch {
        lease: MatchLease,
        item: crate::models::media_item::MediaItemWithLibrary,
        metadata: ProviderMetadata,
        parsed: Option<ParsedFilename>,
        library_type: LibraryType,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    EnrichItem {
        item_id: ItemId,
        library_id: LibraryId,
        metadata: ProviderMetadata,
        parsed: ParsedFilename,
        library_type: LibraryType,
        needs_review: bool,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    EnrichShow {
        show_id: ShowId,
        metadata: ProviderMetadata,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Prepare a show enrichment: show row, seasons and show-level metadata.
    /// Episodes follow in bounded [`WriteCommand::EnrichShowEpisodes`] chunks,
    /// preserving NFO/overrides; returns per-level write counts.
    EnrichShowStart {
        show_id: ShowId,
        metadata: Arc<ProviderMetadata>,
        /// Refresh mode updates verified rows too (never NFO rows).
        refresh: bool,
        reply: oneshot::Sender<Result<EnrichShowFullResult, WriteError>>,
    },
    /// Enrich one bounded chunk of a show's episodes. Sent sequentially by
    /// [`WriteActorHandle::enrich_show_full`] so the actor can run pending
    /// high-priority commands between chunks.
    EnrichShowEpisodes {
        checked: Option<Arc<CheckedEpisodes>>,
        show_id: ShowId,
        library_id: LibraryId,
        metadata: Arc<ProviderMetadata>,
        episodes: Vec<ShowEpisodeRef>,
        /// Refresh mode updates verified rows too (never NFO rows).
        refresh: bool,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Reconcile `show_provider_episode_gaps` for the whole show in one
    /// transaction after all episode chunks have committed. A failed chunk
    /// never reaches this command, leaving the previous gap rows intact.
    EnrichShowFinish {
        show_id: ShowId,
        library_id: LibraryId,
        metadata: Arc<ProviderMetadata>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Enrich one movie/music item (or a lone episode) with the extended
    /// metadata, provider ids and trailers.
    EnrichItemFull {
        item_id: ItemId,
        library_id: LibraryId,
        metadata: ProviderMetadata,
        /// Resolved by the service so the actor doesn't re-query the library type.
        library_type: LibraryType,
        /// True when the match was auto-resolved from ambiguous results (manual
        /// applies pass `false`).
        needs_review: bool,
        /// Refresh mode updates verified rows too (never NFO rows).
        refresh: bool,
        reply: oneshot::Sender<Result<EnrichItemFullResult, WriteError>>,
    },
    /// Record a successful metadata refresh for one matched entity.
    RecordMetadataRefreshSuccess {
        entity_type: RefreshEntityType,
        entity_id: String,
        provider: String,
        provider_key: String,
        now: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Record a failed refresh attempt, bumping the retry budget and backoff.
    RecordMetadataRefreshFailure {
        entity_type: RefreshEntityType,
        entity_id: String,
        provider: String,
        provider_key: String,
        error: String,
        now: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Write a filename-title fallback row, but only when the item has no
    /// metadata row yet or its row is itself a fallback. A verified/provider row
    /// is preserved and the write reports 0 rows affected.
    UpsertFallbackTitle {
        item_id: ItemId,
        title: String,
        needs_review: bool,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    ProbeItem {
        item_id: ItemId,
        library_id: LibraryId,
        probed: Box<ProbedTechnicalInfo>,
        source_mtime: i64,
        source_size: i64,
        probe_version: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    RecordProbeFailure {
        item_id: ItemId,
        source_mtime: i64,
        source_size: i64,
        probe_version: i64,
        error: String,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Replace all markers of one (item, kind, source); an empty slice clears
    /// that layer's rows.
    ReplaceMarkers {
        item_id: ItemId,
        kind: MarkerKind,
        source: MarkerSource,
        markers: Vec<NewMarker>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Delete every `manual` row of the kind, restoring the automatic
    /// (embedded/detection) markers without touching them.
    ClearManualMarkers {
        item_id: ItemId,
        kind: MarkerKind,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Upsert the per-(show, season) analysis record. `attempt_count` is an
    /// [`AttemptCountOp`]: the actor resolves `Preserve`/`Bump` on its own
    /// connection, so there is no read-then-write race.
    UpsertMarkerAnalysis {
        show_id: ShowId,
        season_id: SeasonId,
        status: AnalysisStatus,
        episode_set_hash: String,
        episode_count: i64,
        algorithm_version: i64,
        intro_found: bool,
        credits_found: bool,
        last_error: Option<String>,
        analyzed_at: Option<i64>,
        attempt_count: AttemptCountOp,
        now: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    InsertBatch {
        items: Vec<NewMediaItem>,
        reply: oneshot::Sender<Result<Vec<InsertedMediaItem>, WriteError>>,
    },
    UpdateSizeMtimeBatch {
        updates: Vec<ScanItemUpdate>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    RelinkBatch {
        updates: Vec<RelinkMediaItem>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    ReplaceScanCollisions {
        library_id: LibraryId,
        collisions: Vec<NewScanCollision>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    ClearMissingBatch {
        item_ids: Vec<ItemId>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    MarkMissingBatch {
        item_ids: Vec<ItemId>,
        missing_since: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    RedeemDevice {
        grant: crate::models::session::DeviceGrant,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    ActivatePinOverride {
        token: String,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    DeleteExpiredSessions {
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Keep only the newest `keep` runs of one scheduled task.
    PruneTaskRuns {
        task_id: String,
        keep: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Clear the parked reason on every queued job of one kind, in one
    /// statement (the politeness gate opened again).
    ClearWaitingReason {
        kind: String,
        now: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Bounded per pass, and only for jobs no download still references.
    PruneJobsBefore {
        before: i64,
        limit: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    PruneJobRuns {
        job_id: String,
        keep: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Revoke every session except the one bearing `keep_token`, so the admin's
    /// own device survives a mass sign-out.
    DeleteAllSessionsExcept {
        keep_token: String,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Revoke one account's sessions except `keep_token` — a self-service
    /// password change evicting the caller's other devices.
    DeleteUserSessionsExcept {
        user_id: UserId,
        keep_token: String,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    DeleteLibrary {
        library_id: LibraryId,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    DeleteItem {
        item_id: ItemId,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Delete duplicate members and record the group's resolution in one
    /// savepoint, so the two can never diverge.
    ResolveDuplicates {
        request: ResolveDuplicatesWrite,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    ScaffoldTvHierarchy {
        library_id: LibraryId,
        /// Unique `(normalized_title, season_number, original_title)` triples.
        entries: Vec<(String, i64, String)>,
        reply: oneshot::Sender<Result<ScaffoldMap, WriteError>>,
    },
    CompleteSetup {
        now: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Account and profile share one savepoint, so the "every account has
    /// exactly one profile" invariant can never be half-applied.
    CreateUserWithProfile {
        first_only: bool,
        user: NewUser,
        profile: NewProfile,
        profile_id: ProfileId,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Both UPDATEs share one savepoint, so the admin user+profile edit is a
    /// single atomic write.
    UpdateUserWithProfile {
        user_id: UserId,
        display_name: Option<String>,
        is_admin: bool,
        pin_hash: Option<String>,
        profile_id: ProfileId,
        profile_display_name: String,
        profile_kind: ProfileKind,
        profile_avatar_key: Option<String>,
        profile_max_content_rating: Option<String>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// One statement, so a concurrent position update can never clobber a
    /// completion or its `play_count` increment.
    UpsertPlaybackState {
        id: PlaybackStateId,
        params: UpsertPlaybackState,
        reply: oneshot::Sender<Result<PlaybackState, WriteError>>,
    },
    ComparePlayback {
        mutation: crate::models::playback_state::PlaybackMutation,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// Atomic across `sessions` and `devices`, so a failure can never leave
    /// sessions on a device still presented as live.
    MergeDevices {
        from: DeviceId,
        into: DeviceId,
        last_seen_at: i64,
        now: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// Atomic, so a revoke never leaves an emptied device behind (every device
    /// merged into it is deleted too).
    RevokeDevice {
        id: DeviceId,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// Refresh SQLite query-planner statistics (`PRAGMA optimize`).
    OptimizeDatabase {
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    GenericInsert {
        table: TableName,
        columns: Vec<&'static str>,
        values: Vec<SqlValue>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    GenericUpdate {
        table: TableName,
        set_columns: Vec<&'static str>,
        set_values: Vec<SqlValue>,
        filter_columns: Vec<&'static str>,
        filter_values: Vec<SqlValue>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    GenericDelete {
        table: TableName,
        filter_columns: Vec<&'static str>,
        filter_values: Vec<SqlValue>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    GenericUpsert {
        table: TableName,
        columns: Vec<&'static str>,
        values: Vec<SqlValue>,
        conflict_columns: Vec<&'static str>,
        update_columns: Vec<&'static str>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// Test-only: panics on execution to verify catch_unwind recovery; gated
    /// behind `test-utils` so it never ships in release builds.
    #[cfg(any(test, feature = "test-utils"))]
    TestPanic {
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// Test-only: sleeps inside a command to exercise the per-command timeout.
    #[cfg(any(test, feature = "test-utils"))]
    TestSlow {
        duration_ms: u64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// Test-only: an exclusive background command with a start signal so
    /// scheduling tests can observe high-priority turns between slow chunks.
    #[cfg(any(test, feature = "test-utils"))]
    TestSlowExclusive {
        duration_ms: u64,
        started: Option<tokio::sync::mpsc::UnboundedSender<()>>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
}

impl WriteCommand {
    /// Long background phases that must not share a batch with other writes:
    /// the actor checks the high-priority lane after every one of them.
    fn is_exclusive_background(&self) -> bool {
        match self {
            WriteCommand::ReplaceShowMatch { .. }
            | WriteCommand::ReplaceItemMatch { .. }
            | WriteCommand::EnrichShowStart { .. }
            | WriteCommand::EnrichShowEpisodes { .. }
            | WriteCommand::EnrichShowFinish { .. } => true,
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestSlowExclusive { .. } => true,
            _ => false,
        }
    }
}

/// Named tables recognised by the WriteActor's generic commands.
#[derive(Debug, Clone, Copy)]
pub enum TableName {
    MediaItems,
    Libraries,
    Users,
    Sessions,
    Devices,
    UserFavorites,
    PlaybackState,
    Collections,
    CollectionItems,
    SmartPlaylists,
    WebhookConfigs,
    MetadataOverrides,
    MediaMetadata,
    ShareTokens,
    Downloads,
    Subtitles,
    TrickplayData,
    GenreTags,
    MediaItemCast,
    MediaItemCrew,
    UserLibraries,
    People,
    Profiles,
    ProfilePreferences,
    Genres,
    Artists,
    Albums,
    TvShows,
    TvSeasons,
    AppSettings,
    Backups,
    ScheduledTasks,
    TaskRuns,
    Jobs,
    JobRuns,
    ProviderIds,
    ProviderScores,
    MetadataRefreshState,
    MediaItemTrailers,
    TvShowTrailers,
    TvSeasonTrailers,
    MediaItemImages,
    TvShowImages,
    TvSeasonImages,
    PeopleImages,
    Companies,
    MediaItemCompanies,
    MediaMarkers,
    MarkerAnalysis,
    DuplicateResolutions,
    MetadataTranslations,
    AlternateTitles,
    PersonTranslations,
    Themes,
    ThemeState,
    ShowProviderEpisodeGaps,
}

impl TableName {
    fn as_str(&self) -> &'static str {
        match self {
            TableName::MediaItems => "media_items",
            TableName::Libraries => "libraries",
            TableName::Users => "users",
            TableName::Sessions => "sessions",
            TableName::Devices => "devices",
            TableName::UserFavorites => "user_favorites",
            TableName::PlaybackState => "playback_state",
            TableName::Collections => "collections",
            TableName::CollectionItems => "collection_items",
            TableName::SmartPlaylists => "smart_playlists",
            TableName::WebhookConfigs => "webhook_configs",
            TableName::MetadataOverrides => "metadata_overrides",
            TableName::MediaMetadata => "media_metadata",
            TableName::ShareTokens => "share_tokens",
            TableName::Downloads => "downloads",
            TableName::Subtitles => "subtitles",
            TableName::TrickplayData => "trickplay_data",
            TableName::GenreTags => "media_item_genres",
            TableName::MediaItemCast => "media_item_cast",
            TableName::MediaItemCrew => "media_item_crew",
            TableName::UserLibraries => "user_libraries",
            TableName::People => "people",
            TableName::Profiles => "profiles",
            TableName::ProfilePreferences => "profile_preferences",
            TableName::Genres => "genres",
            TableName::Artists => "artists",
            TableName::Albums => "albums",
            TableName::TvShows => "tv_shows",
            TableName::TvSeasons => "tv_seasons",
            TableName::AppSettings => "app_settings",
            TableName::Backups => "backups",
            TableName::ScheduledTasks => "scheduled_tasks",
            TableName::TaskRuns => "task_runs",
            TableName::Jobs => "jobs",
            TableName::JobRuns => "job_runs",
            TableName::ProviderIds => "provider_ids",
            TableName::ProviderScores => "provider_scores",
            TableName::MetadataRefreshState => "metadata_refresh_state",
            TableName::MediaItemTrailers => "media_item_trailers",
            TableName::TvShowTrailers => "tv_show_trailers",
            TableName::TvSeasonTrailers => "tv_season_trailers",
            TableName::MediaItemImages => "media_item_images",
            TableName::TvShowImages => "tv_show_images",
            TableName::TvSeasonImages => "tv_season_images",
            TableName::PeopleImages => "people_images",
            TableName::Companies => "companies",
            TableName::MediaItemCompanies => "media_item_companies",
            TableName::MediaMarkers => "media_markers",
            TableName::MarkerAnalysis => "marker_analysis",
            TableName::DuplicateResolutions => "duplicate_resolutions",
            TableName::MetadataTranslations => "metadata_translations",
            TableName::AlternateTitles => "alternate_titles",
            TableName::PersonTranslations => "person_translations",
            TableName::Themes => "themes",
            TableName::ThemeState => "theme_state",
            TableName::ShowProviderEpisodeGaps => "show_provider_episode_gaps",
        }
    }
}

/// A type-erased SQL value for generic WriteCommands.
#[derive(Debug, Clone)]
pub enum SqlValue {
    Text(String),
    Integer(i64),
    Real(f64),
    Null,
}

impl SqlValue {
    pub fn text(s: impl Into<String>) -> Self {
        SqlValue::Text(s.into())
    }
    pub fn integer(i: i64) -> Self {
        SqlValue::Integer(i)
    }
    pub fn real(f: f64) -> Self {
        SqlValue::Real(f)
    }
    pub fn null() -> Self {
        SqlValue::Null
    }
    pub fn opt_text(s: Option<impl Into<String>>) -> Self {
        match s {
            Some(v) => SqlValue::Text(v.into()),
            None => SqlValue::Null,
        }
    }
    pub fn opt_integer(i: Option<i64>) -> Self {
        match i {
            Some(v) => SqlValue::Integer(v),
            None => SqlValue::Null,
        }
    }
    pub fn opt_real(f: Option<f64>) -> Self {
        match f {
            Some(v) => SqlValue::Real(v),
            None => SqlValue::Null,
        }
    }
}

/// `(normalized_title, season_number) → SeasonId` map returned by
/// `ScaffoldTvHierarchy`.
type ScaffoldMap = std::collections::HashMap<(String, i64), SeasonId>;

/// Counted per level so the per-item progress ratio isn't inflated by an
/// episode-heavy show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnrichShowFullResult {
    /// Captured before commit for explicit Apply only.
    pub remaining: crate::models::ShowMetadataGaps,
    pub shows_updated: u64,
    pub seasons_updated: u64,
    pub episodes_written: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnrichItemFullResult {
    pub items_written: u64,
}

/// Either a row-count (the common case) or a typed result.
enum CommandOutcome {
    Playback(PlaybackState),
    Rows(u64),
    Inserted(Vec<InsertedMediaItem>),
    Scaffold(ScaffoldMap),
    EnrichShow(EnrichShowFullResult),
    EnrichItem(EnrichItemFullResult),
}

enum ReplyChannel {
    Playback(oneshot::Sender<Result<PlaybackState, WriteError>>),
    Rows(oneshot::Sender<Result<u64, WriteError>>),
    Inserted(oneshot::Sender<Result<Vec<InsertedMediaItem>, WriteError>>),
    Scaffold(oneshot::Sender<Result<ScaffoldMap, WriteError>>),
    EnrichShow(oneshot::Sender<Result<EnrichShowFullResult, WriteError>>),
    EnrichItem(oneshot::Sender<Result<EnrichItemFullResult, WriteError>>),
}

/// Empty strings must never be stored (or seeded into the `provider_ids`
/// registry) as if they were real ids — NFO metadata carries an empty
/// `provider_id`/`provider`.
fn non_empty(value: &str) -> Option<&str> {
    if value.is_empty() { None } else { Some(value) }
}

/// `Some > None`, NaN-safe (f64 has no `Ord`); picks the highest-scored backdrop.
fn cmp_optional_f64(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

pub struct WriteActor {
    high_prio: mpsc::Receiver<WriteCommand>,
    low_prio: mpsc::Receiver<WriteCommand>,
    shutdown: CancellationToken,
    health: WriteHealth,
    command_timeout: Duration,
    conn: SqliteConnection,
    /// An exclusive low-priority command encountered while filling a batch;
    /// held for the next loop so it never shares a transaction with other work.
    pending_low: Option<WriteCommand>,
}

enum BatchFailure {
    Connection(WriteError),
    TimedOut,
}

enum BatchStop {
    TimedOut,
    Connection(WriteError),
    Panicked,
}

async fn bounded_sql<F, T>(timeout: Duration, future: F) -> Result<T, BatchFailure>
where
    F: Future<Output = Result<T, sqlx::Error>>,
{
    match tokio::time::timeout(timeout, future).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(BatchFailure::Connection(WriteError::Connection(error))),
        Err(_elapsed) => Err(BatchFailure::TimedOut),
    }
}

async fn assert_foreign_keys(conn: &mut SqliteConnection) -> Result<(), WriteError> {
    let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(conn)
        .await?;
    if enabled != 1 {
        return Err(WriteError::ForeignKeysDisabled);
    }
    Ok(())
}

#[cfg(any(test, feature = "test-utils"))]
#[allow(clippy::panic)] // deliberate test-only fault injection
fn intentional_test_panic() -> ! {
    panic!("intentional test panic in WriteActor");
}

impl WriteActor {
    pub async fn new(db_path: &std::path::Path) -> Result<(Self, WriteActorHandle), WriteError> {
        Self::new_with_timeout(db_path, DEFAULT_COMMAND_TIMEOUT).await
    }

    pub async fn new_with_timeout(
        db_path: &std::path::Path,
        command_timeout: Duration,
    ) -> Result<(Self, WriteActorHandle), WriteError> {
        let mut conn = crate::db::sqlite_connect_options(db_path, false)
            .connect()
            .await?;
        assert_foreign_keys(&mut conn).await?;

        let (high_tx, high_rx) = mpsc::channel(HIGH_PRIORITY_CAPACITY);
        let (low_tx, low_rx) = mpsc::channel(LOW_PRIORITY_CAPACITY);
        let shutdown = CancellationToken::new();
        let health = WriteHealth::initial();

        let handle = WriteActorHandle {
            matches: Default::default(),
            high_prio: high_tx,
            low_prio: low_tx,
            shutdown: shutdown.clone(),
            health: health.clone(),
        };

        let actor = Self {
            high_prio: high_rx,
            low_prio: low_rx,
            shutdown,
            health,
            command_timeout,
            conn,
            pending_low: None,
        };

        Ok((actor, handle))
    }
    pub fn spawn(mut self) -> tokio::task::JoinHandle<()> {
        let health = self.health.clone();
        tokio::spawn(async move {
            let outcome = std::panic::AssertUnwindSafe(self.run())
                .catch_unwind()
                .await;
            health.mark_unhealthy();
            if outcome.is_err() {
                tracing::error!("write actor panicked — stopping");
            }
            tracing::info!("write actor stopped");
        })
    }
    async fn run(&mut self) {
        loop {
            let mut batch: Vec<WriteCommand> = Vec::with_capacity(64);

            // Never mix priority lanes in one transaction: replies are sent
            // after commit, so batching a user write with background work
            // would make the user request wait for that work.
            Self::drain_channel(&mut batch, &mut self.high_prio);

            if batch.is_empty() {
                if let Some(cmd) = self.pending_low.take() {
                    let exclusive = cmd.is_exclusive_background();
                    batch.push(cmd);
                    if !exclusive {
                        self.drain_low_batch(&mut batch);
                    }
                } else {
                    enum Next {
                        Cancelled,
                        High(Option<WriteCommand>),
                        Low(Option<WriteCommand>),
                    }
                    let next = tokio::select! {
                        biased;
                        _ = self.shutdown.cancelled() => Next::Cancelled,
                        cmd = self.high_prio.recv() => Next::High(cmd),
                        cmd = self.low_prio.recv() => Next::Low(cmd),
                    };
                    match next {
                        Next::Cancelled => break,
                        Next::High(Some(cmd)) => {
                            batch.push(cmd);
                            Self::drain_channel(&mut batch, &mut self.high_prio);
                        }
                        Next::High(None) | Next::Low(None) => break,
                        Next::Low(Some(cmd)) => {
                            let exclusive = cmd.is_exclusive_background();
                            batch.push(cmd);
                            if !exclusive {
                                self.drain_low_batch(&mut batch);
                            }
                        }
                    }
                }
            }

            if let Some(stop) = self.execute_batch(batch).await {
                match stop {
                    BatchStop::TimedOut => {
                        tracing::error!("write actor command timed out — stopping")
                    }
                    BatchStop::Connection(error) => {
                        tracing::error!(%error, "write actor connection failed — stopping")
                    }
                    BatchStop::Panicked => {
                        tracing::error!("write actor panicked — stopping")
                    }
                }
                break;
            }
        }
        self.health.mark_unhealthy();
    }
    /// Drain all immediately-available commands into the batch (cap 64).
    fn drain_channel(batch: &mut Vec<WriteCommand>, rx: &mut mpsc::Receiver<WriteCommand>) {
        while batch.len() < 64 {
            match rx.try_recv() {
                Ok(cmd) => batch.push(cmd),
                Err(_) => break,
            }
        }
    }
    /// Drain low-priority commands up to the batch cap, stopping before an
    /// exclusive background command so it runs in its own transaction.
    fn drain_low_batch(&mut self, batch: &mut Vec<WriteCommand>) {
        while batch.len() < 64 {
            match self.low_prio.try_recv() {
                Ok(cmd) if cmd.is_exclusive_background() => {
                    self.pending_low = Some(cmd);
                    break;
                }
                Ok(cmd) => batch.push(cmd),
                Err(_) => break,
            }
        }
    }
    /// Run a whole batch in one transaction so fsync is amortised. Each command
    /// gets its own SAVEPOINT, so a failing or panicking command rolls back alone
    /// (its caller gets the error) and the rest of the batch commits; only a
    /// SAVEPOINT/COMMIT failure (connection loss) is treated as fatal.
    async fn execute_batch(&mut self, batch: Vec<WriteCommand>) -> Option<BatchStop> {
        let command_timeout = self.command_timeout;
        let result = {
            let batch_ref = &batch;
            std::panic::AssertUnwindSafe(async {
                bounded_sql(
                    command_timeout,
                    sqlx::query("BEGIN IMMEDIATE").execute(&mut self.conn),
                )
                .await?;

                let mut outcomes: Vec<Result<CommandOutcome, WriteError>> =
                    Vec::with_capacity(batch_ref.len());

                for (i, cmd) in batch_ref.iter().enumerate() {
                    // Savepoint name built straight into the SQL — no intermediate
                    // String allocation per command.
                    bounded_sql(
                        command_timeout,
                        sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!("SAVEPOINT sp_{i}"))
                            .build()
                            .execute(&mut self.conn),
                    )
                    .await?;

                    let command_future =
                        std::panic::AssertUnwindSafe(self.execute_one(cmd)).catch_unwind();
                    let r = match tokio::time::timeout(command_timeout, command_future).await {
                        Ok(r) => r,
                        Err(_elapsed) => {
                            // SQLite cannot cancel an in-flight step safely; dropping
                            // the timed-out future and stopping the actor avoids
                            // reusing a connection whose transaction state is unknown.
                            return Err(BatchFailure::TimedOut);
                        }
                    };

                    match r {
                        Ok(Ok(outcome)) => {
                            bounded_sql(
                                command_timeout,
                                sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!("RELEASE sp_{i}"))
                                    .build()
                                    .execute(&mut self.conn),
                            )
                            .await?;
                            outcomes.push(Ok(outcome));
                        }
                        Ok(Err(e)) => {
                            bounded_sql(
                                command_timeout,
                                sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
                                    "ROLLBACK TO sp_{i}"
                                ))
                                .build()
                                .execute(&mut self.conn),
                            )
                            .await?;
                            outcomes.push(Err(e));
                        }
                        Err(_panic) => {
                            bounded_sql(
                                command_timeout,
                                sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
                                    "ROLLBACK TO sp_{i}"
                                ))
                                .build()
                                .execute(&mut self.conn),
                            )
                            .await?;
                            outcomes.push(Err(WriteError::ActorPanicked));
                        }
                    }
                }

                bounded_sql(
                    command_timeout,
                    sqlx::query("COMMIT").execute(&mut self.conn),
                )
                .await?;

                Ok::<_, BatchFailure>(outcomes)
            })
            .catch_unwind()
            .await
        };

        match result {
            Ok(Ok(outcomes)) => {
                for (mut cmd, r) in batch.into_iter().zip(outcomes) {
                    // The actor owns the fence until commit, including when
                    // the caller times out or drops its reply channel.
                    if r.is_ok()
                        && let WriteCommand::ReplaceShowMatch { lease, .. }
                        | WriteCommand::ReplaceItemMatch { lease, .. } = &mut cmd
                    {
                        lease.supersede();
                    }
                    match r {
                        Ok(CommandOutcome::Rows(rows)) => Self::reply_ok(cmd, rows),
                        Ok(CommandOutcome::Playback(state)) => {
                            let ReplyChannel::Playback(tx) = Self::extract_reply(cmd) else {
                                unreachable!("playback result requires playback reply")
                            };
                            let _ = tx.send(Ok(state));
                        }
                        Ok(CommandOutcome::Inserted(items)) => Self::reply_inserted_ok(cmd, items),
                        Ok(CommandOutcome::Scaffold(map)) => Self::reply_scaffold_ok(cmd, map),
                        Ok(CommandOutcome::EnrichShow(res)) => Self::reply_enrich_show_ok(cmd, res),
                        Ok(CommandOutcome::EnrichItem(res)) => Self::reply_enrich_item_ok(cmd, res),
                        Err(e) => Self::reply_err(cmd, e),
                    }
                }
                None
            }
            Ok(Err(BatchFailure::TimedOut)) => {
                // Do not issue ROLLBACK: the SQLite worker may still be stuck in
                // the timed-out statement, so awaiting cleanup would hang shutdown.
                for cmd in batch {
                    Self::reply_err(cmd, WriteError::TimedOut);
                }
                self.health.mark_unhealthy();
                Some(BatchStop::TimedOut)
            }
            Ok(Err(BatchFailure::Connection(e))) => {
                // BEGIN/SAVEPOINT/COMMIT failed: the connection is unrecoverable,
                // so roll back and stop the actor.
                let _ = tokio::time::timeout(
                    command_timeout,
                    sqlx::query("ROLLBACK").execute(&mut self.conn),
                )
                .await;
                let msg = e.to_string();
                for cmd in batch {
                    Self::reply_err(
                        cmd,
                        WriteError::Repository(ModelError::DatabaseError(msg.clone())),
                    );
                }
                self.health.mark_unhealthy();
                Some(BatchStop::Connection(e))
            }
            Err(_panic) => {
                // An outer panic loses the whole batch; stop if the bounded
                // rollback cannot restore a known connection state.
                let rolled_back = matches!(
                    tokio::time::timeout(
                        command_timeout,
                        sqlx::query("ROLLBACK").execute(&mut self.conn),
                    )
                    .await,
                    Ok(Ok(_))
                );
                for cmd in batch {
                    Self::reply_panicked(cmd);
                }
                if rolled_back {
                    None
                } else {
                    self.health.mark_unhealthy();
                    Some(BatchStop::Panicked)
                }
            }
        }
    }
    async fn execute_one(&mut self, cmd: &WriteCommand) -> Result<CommandOutcome, WriteError> {
        match cmd {
            WriteCommand::EnrichItem {
                item_id,
                library_id,
                metadata,
                parsed,
                library_type,
                needs_review,
                ..
            } => self
                .execute_enrich_item(
                    item_id.clone(),
                    library_id.clone(),
                    metadata,
                    parsed,
                    library_type,
                    *needs_review,
                )
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::MaterializeArtwork {
                table,
                subject_id,
                image_id,
                kind,
                url,
                ..
            } => self
                .materialize_artwork(*table, subject_id, image_id, kind, url)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::ReplaceShowMatch {
                show_id,
                library_id,
                metadata,
                checked,
                ..
            } => replacement::within_budget(
                self.command_timeout,
                self.replace_show_match(show_id, library_id, metadata, checked),
            )
            .await
            .map(CommandOutcome::EnrichShow),
            WriteCommand::ReplaceItemMatch {
                item,
                metadata,
                parsed,
                library_type,
                ..
            } => replacement::within_budget(
                self.command_timeout,
                self.replace_item_match(item, metadata, parsed.as_ref(), library_type),
            )
            .await
            .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::EnrichShow {
                show_id, metadata, ..
            } => self
                .execute_enrich_show(show_id.clone(), metadata)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::EnrichShowStart {
                show_id,
                metadata,
                refresh,
                ..
            } => self
                .execute_enrich_show_start(show_id.clone(), metadata.as_ref(), *refresh)
                .await
                .map(CommandOutcome::EnrichShow),
            WriteCommand::EnrichShowEpisodes {
                checked,
                show_id,
                library_id,
                metadata,
                episodes,
                refresh,
                ..
            } => self
                .execute_enrich_show_episodes(
                    show_id.clone(),
                    library_id.clone(),
                    metadata.as_ref(),
                    episodes,
                    *refresh,
                    checked.as_deref(),
                )
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::EnrichShowFinish {
                show_id,
                library_id,
                metadata,
                ..
            } => self
                .execute_enrich_show_finish(show_id.clone(), library_id.clone(), metadata.as_ref())
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::EnrichItemFull {
                item_id,
                metadata,
                library_type,
                needs_review,
                refresh,
                ..
            } => self
                .execute_enrich_item_full(
                    item_id.clone(),
                    metadata,
                    library_type,
                    *needs_review,
                    *refresh,
                )
                .await
                .map(CommandOutcome::EnrichItem),
            WriteCommand::RecordMetadataRefreshSuccess {
                entity_type,
                entity_id,
                provider,
                provider_key,
                now,
                ..
            } => self
                .execute_record_metadata_refresh_success(
                    *entity_type,
                    entity_id,
                    provider,
                    provider_key,
                    *now,
                )
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::RecordMetadataRefreshFailure {
                entity_type,
                entity_id,
                provider,
                provider_key,
                error,
                now,
                ..
            } => self
                .execute_record_metadata_refresh_failure(
                    refresh_state::MetadataRefreshFailureWrite {
                        entity_type: *entity_type,
                        entity_id,
                        provider,
                        provider_key,
                        error,
                        now: *now,
                    },
                )
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::UpsertFallbackTitle {
                item_id,
                title,
                needs_review,
                ..
            } => self
                .execute_upsert_fallback_title(item_id, title, *needs_review)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::ProbeItem {
                item_id,
                probed,
                source_mtime,
                source_size,
                probe_version,
                ..
            } => self
                .execute_probe_item(
                    item_id.clone(),
                    probed,
                    *source_mtime,
                    *source_size,
                    *probe_version,
                )
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::RecordProbeFailure {
                item_id,
                source_mtime,
                source_size,
                probe_version,
                error,
                ..
            } => self
                .execute_record_probe_failure(
                    item_id.clone(),
                    *source_mtime,
                    *source_size,
                    *probe_version,
                    error,
                )
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::ReplaceMarkers {
                item_id,
                kind,
                source,
                markers,
                ..
            } => self
                .execute_replace_markers(item_id.clone(), *kind, *source, markers)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::ClearManualMarkers { item_id, kind, .. } => self
                .execute_clear_manual_markers(item_id.clone(), *kind)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::UpsertMarkerAnalysis {
                show_id,
                season_id,
                status,
                episode_set_hash,
                episode_count,
                algorithm_version,
                intro_found,
                credits_found,
                last_error,
                analyzed_at,
                attempt_count,
                now,
                ..
            } => self
                .execute_upsert_marker_analysis(
                    show_id,
                    season_id,
                    *status,
                    episode_set_hash,
                    *episode_count,
                    *algorithm_version,
                    *intro_found,
                    *credits_found,
                    last_error.as_deref(),
                    *analyzed_at,
                    *attempt_count,
                    *now,
                )
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::InsertBatch { items, .. } => self
                .execute_insert_batch(items)
                .await
                .map(CommandOutcome::Inserted),
            WriteCommand::UpdateSizeMtimeBatch { updates, .. } => self
                .execute_update_size_mtime_batch(updates)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::RelinkBatch { updates, .. } => self
                .execute_relink_batch(updates)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::ReplaceScanCollisions {
                library_id,
                collisions,
                ..
            } => self
                .execute_replace_scan_collisions(library_id, collisions)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::ClearMissingBatch { item_ids, .. } => self
                .execute_clear_missing_batch(item_ids)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::MarkMissingBatch {
                item_ids,
                missing_since,
                ..
            } => self
                .execute_mark_missing_batch(item_ids, *missing_since)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::RedeemDevice { grant, .. } => self
                .execute_redeem_device(grant)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::ActivatePinOverride { token, .. } => self
                .execute_activate_pin_override(token.as_str())
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::DeleteExpiredSessions { .. } => self
                .execute_delete_expired_sessions()
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::PruneTaskRuns { task_id, keep, .. } => self
                .execute_prune_task_runs(task_id, *keep)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::ClearWaitingReason { kind, now, .. } => self
                .execute_clear_waiting_reason(kind, *now)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::PruneJobsBefore { before, limit, .. } => self
                .execute_prune_jobs_before(*before, *limit)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::PruneJobRuns { job_id, keep, .. } => self
                .execute_prune_job_runs(job_id, *keep)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::DeleteAllSessionsExcept { keep_token, .. } => self
                .execute_delete_all_sessions_except(keep_token)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::DeleteUserSessionsExcept {
                user_id,
                keep_token,
                ..
            } => self
                .execute_delete_user_sessions_except(user_id, keep_token)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::DeleteLibrary { library_id, .. } => self
                .execute_delete_library(library_id)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::DeleteItem { item_id, .. } => self
                .execute_delete_item(item_id)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::ResolveDuplicates { request, .. } => self
                .execute_resolve_duplicates(request)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::ScaffoldTvHierarchy {
                library_id,
                entries,
                ..
            } => self
                .execute_scaffold_tv_hierarchy(library_id, entries)
                .await
                .map(CommandOutcome::Scaffold),
            WriteCommand::CompleteSetup { now, .. } => {
                let now = *now;
                let result = sqlx::query!(
                    "UPDATE installation_state SET setup_completed_at = ? WHERE id = 'server' AND setup_completed_at IS NULL",
                    now
                )
                .execute(&mut self.conn)
                .await?;
                Ok(CommandOutcome::Rows(result.rows_affected()))
            }
            WriteCommand::CreateUserWithProfile {
                first_only,
                user,
                profile,
                profile_id,
                ..
            } => self
                .execute_create_user_with_profile(user, profile, profile_id, *first_only)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::UpdateUserWithProfile {
                user_id,
                display_name,
                is_admin,
                pin_hash,
                profile_id,
                profile_display_name,
                profile_kind,
                profile_avatar_key,
                profile_max_content_rating,
                ..
            } => self
                .execute_update_user_with_profile(
                    user_id,
                    display_name.as_deref(),
                    *is_admin,
                    pin_hash.as_deref(),
                    profile_id,
                    profile_display_name,
                    *profile_kind,
                    profile_avatar_key.as_deref(),
                    profile_max_content_rating.as_deref(),
                )
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::GenericInsert {
                table,
                columns,
                values,
                ..
            } => self
                .execute_generic_insert(*table, columns, values)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::GenericUpdate {
                table,
                set_columns,
                set_values,
                filter_columns,
                filter_values,
                ..
            } => self
                .execute_generic_update(
                    *table,
                    set_columns,
                    set_values,
                    filter_columns,
                    filter_values,
                )
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::GenericDelete {
                table,
                filter_columns,
                filter_values,
                ..
            } => self
                .execute_generic_delete(*table, filter_columns, filter_values)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::GenericUpsert {
                table,
                columns,
                values,
                conflict_columns,
                update_columns,
                ..
            } => self
                .execute_generic_upsert(*table, columns, values, conflict_columns, update_columns)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::UpsertPlaybackState { id, params, .. } => self
                .execute_upsert_playback_state(id, params, false)
                .await
                .map(CommandOutcome::Playback),
            WriteCommand::ComparePlayback { mutation, .. } => self
                .execute_compare_playback(mutation)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::MergeDevices {
                from,
                into,
                last_seen_at,
                now,
                ..
            } => self
                .execute_merge_devices(from, into, *last_seen_at, *now)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::RevokeDevice { id, .. } => self
                .execute_revoke_device(id)
                .await
                .map(CommandOutcome::Rows),
            WriteCommand::OptimizeDatabase { .. } => self
                .execute_optimize_database()
                .await
                .map(CommandOutcome::Rows),
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestPanic { .. } => intentional_test_panic(),
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestSlow { duration_ms, .. } => {
                tokio::time::sleep(Duration::from_millis(*duration_ms)).await;
                Ok(CommandOutcome::Rows(0))
            }
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestSlowExclusive {
                duration_ms,
                started,
                ..
            } => {
                if let Some(started) = started {
                    let _ = started.send(());
                }
                tokio::time::sleep(Duration::from_millis(*duration_ms)).await;
                Ok(CommandOutcome::Rows(0))
            }
        }
    }

    fn reply_ok(cmd: WriteCommand, rows: u64) {
        match Self::extract_reply(cmd) {
            ReplyChannel::Playback(_) => unreachable!("playback requires a state result"),
            ReplyChannel::Rows(tx) => {
                let _ = tx.send(Ok(rows));
            }
            ReplyChannel::Inserted(_) => {
                unreachable!("InsertBatch uses reply_inserted_ok")
            }
            ReplyChannel::Scaffold(_) => {
                unreachable!("ScaffoldTvHierarchy uses reply_scaffold_ok")
            }
            ReplyChannel::EnrichShow(_) | ReplyChannel::EnrichItem(_) => {
                unreachable!("enrich commands use reply_enrich_*_ok")
            }
        }
    }
    fn reply_inserted_ok(cmd: WriteCommand, items: Vec<InsertedMediaItem>) {
        match Self::extract_reply(cmd) {
            ReplyChannel::Inserted(tx) => {
                let _ = tx.send(Ok(items));
            }
            _ => unreachable!("InsertBatch routed to ReplyChannel::Inserted"),
        }
    }
    fn reply_enrich_show_ok(cmd: WriteCommand, res: EnrichShowFullResult) {
        match Self::extract_reply(cmd) {
            ReplyChannel::EnrichShow(tx) => {
                let _ = tx.send(Ok(res));
            }
            _ => unreachable!("EnrichShowStart routed to ReplyChannel::EnrichShow"),
        }
    }
    fn reply_enrich_item_ok(cmd: WriteCommand, res: EnrichItemFullResult) {
        match Self::extract_reply(cmd) {
            ReplyChannel::EnrichItem(tx) => {
                let _ = tx.send(Ok(res));
            }
            _ => unreachable!("EnrichItemFull routed to ReplyChannel::EnrichItem"),
        }
    }
    fn reply_scaffold_ok(cmd: WriteCommand, map: ScaffoldMap) {
        match Self::extract_reply(cmd) {
            ReplyChannel::Playback(_) => unreachable!("playback requires a state result"),
            ReplyChannel::Scaffold(tx) => {
                let _ = tx.send(Ok(map));
            }
            ReplyChannel::Rows(_) => unreachable!("rows command uses reply_ok"),
            ReplyChannel::Inserted(_) => unreachable!("InsertBatch uses reply_inserted_ok"),
            ReplyChannel::EnrichShow(_) | ReplyChannel::EnrichItem(_) => {
                unreachable!("enrich commands use reply_enrich_*_ok")
            }
        }
    }
    fn reply_err(cmd: WriteCommand, err: WriteError) {
        match Self::extract_reply(cmd) {
            ReplyChannel::Playback(tx) => {
                let _ = tx.send(Err(err));
            }
            ReplyChannel::Rows(tx) => {
                let _ = tx.send(Err(err));
            }
            ReplyChannel::Inserted(tx) => {
                let _ = tx.send(Err(err));
            }
            ReplyChannel::Scaffold(tx) => {
                let _ = tx.send(Err(err));
            }
            ReplyChannel::EnrichShow(tx) => {
                let _ = tx.send(Err(err));
            }
            ReplyChannel::EnrichItem(tx) => {
                let _ = tx.send(Err(err));
            }
        }
    }
    fn reply_panicked(cmd: WriteCommand) {
        Self::reply_err(cmd, WriteError::ActorPanicked);
    }
    fn extract_reply(cmd: WriteCommand) -> ReplyChannel {
        match cmd {
            WriteCommand::ScaffoldTvHierarchy { reply, .. } => ReplyChannel::Scaffold(reply),
            WriteCommand::ReplaceShowMatch { reply, .. }
            | WriteCommand::EnrichShowStart { reply, .. } => ReplyChannel::EnrichShow(reply),
            WriteCommand::EnrichItemFull { reply, .. } => ReplyChannel::EnrichItem(reply),
            WriteCommand::InsertBatch { reply, .. } => ReplyChannel::Inserted(reply),
            WriteCommand::UpsertPlaybackState { reply, .. } => ReplyChannel::Playback(reply),
            WriteCommand::MaterializeArtwork { reply, .. }
            | WriteCommand::ReplaceItemMatch { reply, .. }
            | WriteCommand::EnrichItem { reply, .. }
            | WriteCommand::EnrichShow { reply, .. }
            | WriteCommand::EnrichShowEpisodes { reply, .. }
            | WriteCommand::EnrichShowFinish { reply, .. }
            | WriteCommand::UpsertFallbackTitle { reply, .. }
            | WriteCommand::RecordMetadataRefreshSuccess { reply, .. }
            | WriteCommand::RecordMetadataRefreshFailure { reply, .. }
            | WriteCommand::ProbeItem { reply, .. }
            | WriteCommand::RecordProbeFailure { reply, .. }
            | WriteCommand::UpdateSizeMtimeBatch { reply, .. }
            | WriteCommand::RelinkBatch { reply, .. }
            | WriteCommand::ReplaceScanCollisions { reply, .. }
            | WriteCommand::ClearMissingBatch { reply, .. }
            | WriteCommand::MarkMissingBatch { reply, .. }
            | WriteCommand::RedeemDevice { reply, .. }
            | WriteCommand::ActivatePinOverride { reply, .. }
            | WriteCommand::DeleteExpiredSessions { reply, .. }
            | WriteCommand::PruneTaskRuns { reply, .. }
            | WriteCommand::ClearWaitingReason { reply, .. }
            | WriteCommand::PruneJobsBefore { reply, .. }
            | WriteCommand::PruneJobRuns { reply, .. }
            | WriteCommand::DeleteAllSessionsExcept { reply, .. }
            | WriteCommand::DeleteUserSessionsExcept { reply, .. }
            | WriteCommand::DeleteLibrary { reply, .. }
            | WriteCommand::DeleteItem { reply, .. }
            | WriteCommand::ResolveDuplicates { reply, .. }
            | WriteCommand::CompleteSetup { reply, .. }
            | WriteCommand::CreateUserWithProfile { reply, .. }
            | WriteCommand::UpdateUserWithProfile { reply, .. }
            | WriteCommand::GenericInsert { reply, .. }
            | WriteCommand::GenericUpdate { reply, .. }
            | WriteCommand::GenericDelete { reply, .. }
            | WriteCommand::GenericUpsert { reply, .. }
            | WriteCommand::ComparePlayback { reply, .. }
            | WriteCommand::MergeDevices { reply, .. }
            | WriteCommand::RevokeDevice { reply, .. }
            | WriteCommand::OptimizeDatabase { reply, .. }
            | WriteCommand::ReplaceMarkers { reply, .. }
            | WriteCommand::ClearManualMarkers { reply, .. }
            | WriteCommand::UpsertMarkerAnalysis { reply, .. } => ReplyChannel::Rows(reply),
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestPanic { reply, .. } => ReplyChannel::Rows(reply),
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestSlow { reply, .. } => ReplyChannel::Rows(reply),
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestSlowExclusive { reply, .. } => ReplyChannel::Rows(reply),
        }
    }
}

mod artwork;
mod batch;
mod devices;
mod enrich;
mod generic;
mod genre_catalog;
mod linkage;
mod localized;
mod maintenance;
mod markers;
mod match_ticket;
pub use match_ticket::{MatchLease, MatchTicket};
mod playback;
mod probe;
mod refresh_state;
mod replacement;
mod scores;
mod sessions;

pub use genre_catalog::sync_genre_catalog;

#[cfg(test)]
mod tests;
