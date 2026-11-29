//! Single-writer architecture for SQLite — every write in the application
//! goes through exactly one serial writer; nothing else ever opens a write
//! transaction.
//!
//! See `docs/plans/archive/write-actor.md` for the full design rationale.

use crate::models::{
    album::{self, NewAlbum},
    artist::{self, Artist},
    duplicate_resolution::DuplicateAction,
    marker_analysis::{AnalysisStatus, AttemptCountOp},
    media_item::NewMediaItem,
    profile::NewProfile,
    tv_season::{self, TvSeason},
    tv_show::{self, TvShow},
    user::NewUser,
    LibraryType, MarkerKind, MarkerSource, ModelError, NewMarker, UpsertPlaybackState,
};
use crate::util::normalize_genre_name;
use crate::{
    AlbumId, ArtistId, CompanyId, DeviceId, DuplicateResolutionId, GenreId, ImageId, ItemId,
    LibraryId, MediaAudioTrackId, MediaItemCastId, MediaItemCompanyId, MediaItemCrewId,
    MediaItemGenreId, MediaMarkerId, MediaMetadataId, MediaTechnicalInfoId, PersonId,
    PlaybackStateId, ProfileId, ProviderIdRowId, SeasonId, ShowId, SubtitleId, TrailerId, UserId,
};
use futures_util::FutureExt;
use mariner_types::probe::classify_chapter;
use mariner_types::providers::{
    ProviderCastMember, ProviderCompany, ProviderCrewMember, ProviderEpisode, ProviderGenre,
    ProviderImage, ProviderMetadata, ProviderRemoteId, ProviderTrailer,
};
use mariner_types::ParsedFilename;
use mariner_types::ProbedTechnicalInfo;
use mariner_types::ProfileKind;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::ConnectOptions;
use sqlx::SqliteConnection;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// A person descriptor distilled for id-reconciliation in the write path:
/// `(name, provider_id, image_url, remote_ids)`.
type PersonMember<'a> = (
    &'a str,
    Option<&'a str>,
    Option<&'a str>,
    &'a [ProviderRemoteId],
);
/// A genre descriptor distilled for id-reconciliation: `(name, provider_id, remote_ids)`.
type GenreMember<'a> = (&'a str, Option<&'a str>, &'a [ProviderRemoteId]);
/// A company descriptor distilled for id-reconciliation: `(name, provider_id, slug)`.
type CompanyMember<'a> = (&'a str, Option<&'a str>, Option<&'a str>);

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors from the WriteActor.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum WriteError {
    /// A repository/domain-model error.
    #[error(transparent)]
    Repository(#[from] ModelError),

    /// The actor's connection failed (unrecoverable — the actor will stop).
    #[error("database connection error: {0}")]
    Connection(#[from] sqlx::Error),

    /// A command caused a panic inside the actor. The batch was rolled back.
    #[error("write actor panicked while processing a command")]
    ActorPanicked,

    /// The actor is not running (channel closed — shutdown or startup error).
    #[error("write actor is not running")]
    NotRunning,

    /// A command was malformed (e.g., column/value length mismatch).
    #[error("invalid write command: {0}")]
    InvalidCommand(String),
}

impl From<mariner_types::TypeError> for WriteError {
    fn from(err: mariner_types::TypeError) -> Self {
        WriteError::Repository(ModelError::from(err))
    }
}

impl WriteError {
    /// True if this error is a SQLite `UNIQUE` constraint violation.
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
/// `High` is for user-initiated writes (a request the user is waiting on);
/// `Low` is for background work (scan, enrichment, probe, trickplay, cleanup).
/// The actor drains the high-priority channel before the low-priority one, so
/// a user action never queues behind a library-wide scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritePriority {
    High,
    Low,
}

// ---------------------------------------------------------------------------
// WriteActorHandle
// ---------------------------------------------------------------------------

/// A handle to the WriteActor — used by callers to send write commands.
///
/// Both lanes are **bounded**; producers await the send, so a scan/enrichment
/// burst applies backpressure instead of growing memory without bound. The
/// high lane is for user-initiated work (a request is waiting), the low lane
/// for background work.
#[derive(Clone, Debug)]
pub struct WriteActorHandle {
    high_prio: mpsc::Sender<WriteCommand>,
    low_prio: mpsc::Sender<WriteCommand>,
    shutdown: CancellationToken,
}

/// High-priority (interactive) lane capacity.
const HIGH_PRIORITY_CAPACITY: usize = 1_024;
/// Low-priority (background) lane capacity.
const LOW_PRIORITY_CAPACITY: usize = 8_192;

impl WriteActorHandle {
    /// Send a command through the high-priority channel (user actions).
    pub async fn send_high(&self, cmd: WriteCommand) -> Result<(), WriteError> {
        tokio::select! {
            biased;
            _ = self.shutdown.cancelled() => Err(WriteError::NotRunning),
            result = self.high_prio.send(cmd) => result.map_err(|_| WriteError::NotRunning),
        }
    }

    /// Send a command through the low-priority channel (background work).
    pub async fn send_low(&self, cmd: WriteCommand) -> Result<(), WriteError> {
        tokio::select! {
            biased;
            _ = self.shutdown.cancelled() => Err(WriteError::NotRunning),
            result = self.low_prio.send(cmd) => result.map_err(|_| WriteError::NotRunning),
        }
    }

    /// Stop accepting new writes. The actor drains the already-queued batch and
    /// exits; callers awaiting a send see [`WriteError::NotRunning`].
    pub fn shutdown(&self) {
        self.shutdown.cancel();
    }

    // ── Convenience async senders (for service methods) ────────────────────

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

    /// Send a GenericUpdate and await the result. Returns the number of rows affected.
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

    /// Send a GenericDelete and await the result. Returns the number of rows affected.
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

    /// Send a GenericUpsert and await the result. Returns the number of rows affected.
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

    /// Send a `DeleteItem` command and await the result.
    pub async fn delete_item(&self, item_id: ItemId) -> Result<(), WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_high(WriteCommand::DeleteItem { item_id, reply: tx })
            .await?;
        rx.await.map_err(|_| WriteError::NotRunning)??;
        Ok(())
    }

    /// Delete duplicate members and record their resolution in one savepoint —
    /// the DB can never be left with members removed but no resolution.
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

    /// Keep only the newest `keep` runs of one scheduled task. Background
    /// housekeeping, so it uses the low-priority lane.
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

    /// Clear the parked reason for queued jobs of one kind (bulk, one write).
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

    /// Delete terminal jobs finished before `before`, bounded per pass.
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

    /// Keep only the newest `keep` runs of one job.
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

    /// Send a `ScaffoldTvHierarchy` command and await the `(title, season) →
    /// SeasonId` map. Background write (scan pipeline), so it uses `send_low`.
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
}

// ---------------------------------------------------------------------------
// WriteCommand enum
// ---------------------------------------------------------------------------

/// Cohesive inputs for a duplicate resolution write — the delete-members +
/// record-resolution savepoint is one command.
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
    /// Enrich a TV show AND its full season → episode subtree from one resolved
    /// `ProviderMetadata` (which now carries episodes in `ProviderSeason`). Fills
    /// show/season/episode metadata (NFO/override-preserving), records provider
    /// ids, and persists trailers. Returns episode/season/show write counts.
    EnrichShowFull {
        show_id: ShowId,
        library_id: LibraryId,
        metadata: ProviderMetadata,
        reply: oneshot::Sender<Result<EnrichShowFullResult, WriteError>>,
    },
    /// Enrich a single media item (movie/music, or a lone episode) with the
    /// extended metadata + provider ids + trailers.
    EnrichItemFull {
        item_id: ItemId,
        library_id: LibraryId,
        metadata: ProviderMetadata,
        /// Registry entity type for this item ('movie' | 'episode'), resolved
        /// by the service so the actor doesn't re-query the library type.
        library_type: LibraryType,
        /// Whether the match was auto-resolved from ambiguous search results
        /// (manual applies pass `false`).
        needs_review: bool,
        reply: oneshot::Sender<Result<EnrichItemFullResult, WriteError>>,
    },
    ProbeItem {
        item_id: ItemId,
        library_id: LibraryId,
        probed: Box<ProbedTechnicalInfo>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Replace all markers of one (item, kind, source) with `markers` — the
    /// source-scoped write of D-2. An empty slice clears that layer's rows.
    ReplaceMarkers {
        item_id: ItemId,
        kind: MarkerKind,
        source: MarkerSource,
        markers: Vec<NewMarker>,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Delete every `manual` row of the kind — restore the automatic
    /// (embedded/detection) markers without touching them (D-2).
    ClearManualMarkers {
        item_id: ItemId,
        kind: MarkerKind,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Upsert the per-(show, season) analysis record (D-7). `attempt_count`
    /// is an [`AttemptCountOp`]: the actor resolves the stored value for
    /// `Preserve`/`Bump` on its own connection (single writer, no race).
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
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    UpdateSizeMtimeBatch {
        updates: Vec<(ItemId, i64, i64)>,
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
    /// Delete terminal jobs finished before `before` that no download still
    /// references, bounded per pass.
    PruneJobsBefore {
        before: i64,
        limit: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Keep only the newest `keep` runs of one job.
    PruneJobRuns {
        job_id: String,
        keep: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Revoke every session except the one bearing `keep_token` — the
    /// admin's own device survives a mass sign-out (settings page).
    DeleteAllSessionsExcept {
        keep_token: String,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Revoke every session of one user except the one bearing `keep_token` —
    /// a self-service password change evicting the caller's other devices,
    /// scoped to that account only.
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
        /// Typed reply: the `(normalized_title, season_number) → SeasonId` map.
        reply: oneshot::Sender<Result<ScaffoldMap, WriteError>>,
    },
    /// Create an account and its profile together. Both inserts share one
    /// savepoint, so a failure in either rolls back both — the "every account
    /// has exactly one profile" invariant cannot be left half-applied.
    CreateUserWithProfile {
        user: NewUser,
        profile: NewProfile,
        profile_id: ProfileId,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    /// Update an account and its profile together. Both UPDATEs share one
    /// savepoint, so a failure in either rolls back both — the admin
    /// user+profile edit is a single atomic write.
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

    /// Atomic playback-state upsert that also maintains the completed-viewing
    /// counter — one statement, so a concurrent position update can never
    /// clobber a completion or its `play_count` increment.
    UpsertPlaybackState {
        id: PlaybackStateId,
        params: UpsertPlaybackState,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// Merge one client device into another — atomic across `sessions` and
    /// `devices`, so a failure can never leave sessions on a device still
    /// presented as live.
    MergeDevices {
        from: DeviceId,
        into: DeviceId,
        last_seen_at: i64,
        now: i64,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// End every session on a device and delete it (with every device merged
    /// into it) — atomic, so a revoke never leaves an emptied device behind.
    RevokeDevice {
        id: DeviceId,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    /// Refresh SQLite query-planner statistics (`PRAGMA optimize`).
    OptimizeDatabase {
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },

    // ── Generic single-table commands (for repo migration) ────────────────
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

    /// Test-only: panics on execution to verify catch_unwind recovery.
    /// Gated behind `test-utils` so it never ships in release builds.
    #[cfg(any(test, feature = "test-utils"))]
    TestPanic {
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
}

// ── Generic command support types ──────────────────────────────────────────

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
    Themes,
    ThemeState,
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
            TableName::Themes => "themes",
            TableName::ThemeState => "theme_state",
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

// ---------------------------------------------------------------------------
// WriteActor
// ---------------------------------------------------------------------------

/// Typed reply payload of `ScaffoldTvHierarchy`: a
/// `(normalized_title, season_number) → SeasonId` map.
type ScaffoldMap = std::collections::HashMap<(String, i64), SeasonId>;

/// Counts returned by `EnrichShowFull` — used to report progress without
/// inflating the per-item ratio (decision D7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnrichShowFullResult {
    pub shows_updated: u64,
    pub seasons_updated: u64,
    pub episodes_written: u64,
}

/// Counts returned by `EnrichItemFull`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnrichItemFullResult {
    pub items_written: u64,
}

/// Result of a single `WriteCommand` execution: either a row-count (the
/// common case) or a typed result (scaffold map / enrich counts).
enum CommandOutcome {
    Rows(u64),
    Scaffold(ScaffoldMap),
    EnrichShow(EnrichShowFullResult),
    EnrichItem(EnrichItemFullResult),
}

/// Type-erased reply channel for a `WriteCommand`. Commands that return a
/// typed value carry a different reply payload than the common
/// `Result<u64, WriteError>`.
enum ReplyChannel {
    Rows(oneshot::Sender<Result<u64, WriteError>>),
    Scaffold(oneshot::Sender<Result<ScaffoldMap, WriteError>>),
    EnrichShow(oneshot::Sender<Result<EnrichShowFullResult, WriteError>>),
    EnrichItem(oneshot::Sender<Result<EnrichItemFullResult, WriteError>>),
}

/// `Some(s)` when `s` is non-empty, else `None` — NFO-derived metadata carries
/// an empty `provider_id`/`provider`, and an empty string must never be stored
/// (or seeded into the `provider_ids` registry) as if it were a real id.
fn non_empty(value: &str) -> Option<&str> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Total-ish ordering for optional `f64` values (f64 has no `Ord` — NaN-safe
/// via `partial_cmp` with a fallback). `Some > None`; used by
/// [`WriteActor::best_backdrop_url`] to pick the highest-scored backdrop.
fn cmp_optional_f64(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

/// The single-writer actor.
pub struct WriteActor {
    high_prio: mpsc::Receiver<WriteCommand>,
    low_prio: mpsc::Receiver<WriteCommand>,
    shutdown: CancellationToken,
    conn: SqliteConnection,
}

#[cfg(any(test, feature = "test-utils"))]
#[allow(clippy::panic)] // deliberate test-only fault injection
fn intentional_test_panic() -> ! {
    panic!("intentional test panic in WriteActor");
}

impl WriteActor {
    /// Open a new write connection and return the actor + a handle for callers.
    pub async fn new(db_path: &std::path::Path) -> Result<(Self, WriteActorHandle), WriteError> {
        let conn = SqliteConnectOptions::new()
            .filename(db_path)
            .create_if_missing(false)
            .pragma("journal_mode", "WAL")
            .pragma("synchronous", "NORMAL")
            .pragma("busy_timeout", "5000")
            .busy_timeout(std::time::Duration::from_secs(5))
            .connect()
            .await?;

        let (high_tx, high_rx) = mpsc::channel(HIGH_PRIORITY_CAPACITY);
        let (low_tx, low_rx) = mpsc::channel(LOW_PRIORITY_CAPACITY);
        let shutdown = CancellationToken::new();

        let handle = WriteActorHandle {
            high_prio: high_tx,
            low_prio: low_tx,
            shutdown: shutdown.clone(),
        };

        let actor = Self {
            high_prio: high_rx,
            low_prio: low_rx,
            shutdown,
            conn,
        };

        Ok((actor, handle))
    }
    /// Spawn the actor's processing loop as a background task.
    pub fn spawn(mut self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            self.run().await;
            tracing::info!("write actor stopped");
        })
    }
    /// Main processing loop.
    async fn run(&mut self) {
        loop {
            let mut batch: Vec<WriteCommand> = Vec::with_capacity(64);

            // Drain high-priority first, then low-priority.
            Self::drain_channel(&mut batch, &mut self.high_prio);
            Self::drain_channel(&mut batch, &mut self.low_prio);

            if batch.is_empty() {
                match tokio::select! {
                    _ = self.shutdown.cancelled() => break,
                    cmd = self.high_prio.recv() => cmd,
                    cmd = self.low_prio.recv() => cmd,
                } {
                    Some(cmd) => batch.push(cmd),
                    None => break,
                }
            }

            if !batch.is_empty() && !self.execute_batch(batch).await {
                tracing::error!("write actor connection failed — stopping");
                break;
            }
        }
    }
    /// Drain all available commands from a channel into the batch (up to 64).
    fn drain_channel(batch: &mut Vec<WriteCommand>, rx: &mut mpsc::Receiver<WriteCommand>) {
        while batch.len() < 64 {
            match rx.try_recv() {
                Ok(cmd) => batch.push(cmd),
                Err(_) => break,
            }
        }
    }
    /// Execute a batch of commands as one transaction for amortised fsync (D2).
    /// Each command is wrapped in its own SAVEPOINT so a single failure only
    /// rolls back that command — unrelated commands in the batch are unaffected.
    ///
    /// Commands execute in drain order (high-priority first, then low — D1).
    ///
    /// Panic recovery (D5): each command has its own `catch_unwind`. A panic
    /// in one command rolls back to its savepoint, replies `ActorPanicked` to
    /// that command's caller, and the loop continues. The outer `catch_unwind`
    /// covers only infrastructure failures (SAVEPOINT/COMMIT connection loss).
    async fn execute_batch(&mut self, batch: Vec<WriteCommand>) -> bool {
        // Outer catch_unwind: infrastructure-only (SAVEPOINT/COMMIT errors).
        let result = {
            let batch_ref = &batch;
            std::panic::AssertUnwindSafe(async {
                sqlx::query("BEGIN IMMEDIATE")
                    .execute(&mut self.conn)
                    .await
                    .map_err(WriteError::Connection)?;

                let mut outcomes: Vec<Result<CommandOutcome, WriteError>> =
                    Vec::with_capacity(batch_ref.len());

                for (i, cmd) in batch_ref.iter().enumerate() {
                    // Savepoint names embed the command index — built directly
                    // into the SQL (one allocation each) instead of allocating
                    // an intermediate name string per command.
                    sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!("SAVEPOINT sp_{i}"))
                        .build()
                        .execute(&mut self.conn)
                        .await
                        .map_err(WriteError::Connection)?;

                    // Per-command catch_unwind: a panic here only affects
                    // this command's savepoint. Adjacent commands continue.
                    let r = std::panic::AssertUnwindSafe(self.execute_one(cmd))
                        .catch_unwind()
                        .await;

                    match r {
                        Ok(Ok(outcome)) => {
                            sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!("RELEASE sp_{i}"))
                                .build()
                                .execute(&mut self.conn)
                                .await
                                .map_err(WriteError::Connection)?;
                            outcomes.push(Ok(outcome));
                        }
                        Ok(Err(e)) => {
                            sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!("ROLLBACK TO sp_{i}"))
                                .build()
                                .execute(&mut self.conn)
                                .await
                                .map_err(WriteError::Connection)?;
                            outcomes.push(Err(e));
                        }
                        Err(_panic) => {
                            sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!("ROLLBACK TO sp_{i}"))
                                .build()
                                .execute(&mut self.conn)
                                .await
                                .map_err(WriteError::Connection)?;
                            outcomes.push(Err(WriteError::ActorPanicked));
                        }
                    }
                }

                sqlx::query("COMMIT")
                    .execute(&mut self.conn)
                    .await
                    .map_err(WriteError::Connection)?;

                Ok::<_, WriteError>(outcomes)
            })
            .catch_unwind()
            .await
        };

        match result {
            Ok(Ok(outcomes)) => {
                for (cmd, r) in batch.into_iter().zip(outcomes) {
                    match r {
                        Ok(CommandOutcome::Rows(rows)) => Self::reply_ok(cmd, rows),
                        Ok(CommandOutcome::Scaffold(map)) => Self::reply_scaffold_ok(cmd, map),
                        Ok(CommandOutcome::EnrichShow(res)) => Self::reply_enrich_show_ok(cmd, res),
                        Ok(CommandOutcome::EnrichItem(res)) => Self::reply_enrich_item_ok(cmd, res),
                        Err(e) => Self::reply_err(cmd, e),
                    }
                }
                true
            }
            Ok(Err(e)) => {
                // Infrastructure failure (BEGIN/SAVEPOINT/COMMIT) — the
                // connection is unrecoverable. Roll back and stop the actor.
                let _ = sqlx::query("ROLLBACK").execute(&mut self.conn).await;
                let msg = e.to_string();
                for cmd in batch {
                    Self::reply_err(
                        cmd,
                        WriteError::Repository(ModelError::DatabaseError(msg.clone())),
                    );
                }
                false
            }
            Err(_panic) => {
                // Outer-loop panic — entire batch lost, but the actor continues (D5).
                let _ = sqlx::query("ROLLBACK").execute(&mut self.conn).await;
                for cmd in batch {
                    Self::reply_panicked(cmd);
                }
                true
            }
        }
    }
    /// Execute a single command against the actor's connection.
    /// Returns either a row-count or a typed `ScaffoldTvHierarchy` map.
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
            WriteCommand::EnrichShow {
                show_id, metadata, ..
            } => self
                .execute_enrich_show(show_id.clone(), metadata)
                .await
                .map(|()| CommandOutcome::Rows(1)),
            WriteCommand::EnrichShowFull {
                show_id,
                library_id,
                metadata,
                ..
            } => self
                .execute_enrich_show_full(show_id.clone(), library_id.clone(), metadata)
                .await
                .map(CommandOutcome::EnrichShow),
            WriteCommand::EnrichItemFull {
                item_id,
                metadata,
                library_type,
                needs_review,
                ..
            } => self
                .execute_enrich_item_full(item_id.clone(), metadata, library_type, *needs_review)
                .await
                .map(CommandOutcome::EnrichItem),
            WriteCommand::ProbeItem {
                item_id, probed, ..
            } => self
                .execute_probe_item(item_id.clone(), probed)
                .await
                .map(|()| CommandOutcome::Rows(1)),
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
                .map(CommandOutcome::Rows),
            WriteCommand::UpdateSizeMtimeBatch { updates, .. } => self
                .execute_update_size_mtime_batch(updates)
                .await
                .map(|()| CommandOutcome::Rows(1)),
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
            WriteCommand::CreateUserWithProfile {
                user,
                profile,
                profile_id,
                ..
            } => self
                .execute_create_user_with_profile(user, profile, profile_id)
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
                .execute_upsert_playback_state(id, params)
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
        }
    }

    // ── Command handlers ───────────────────────────────────────────────────
    fn reply_ok(cmd: WriteCommand, rows: u64) {
        match Self::extract_reply(cmd) {
            ReplyChannel::Rows(tx) => {
                let _ = tx.send(Ok(rows));
            }
            ReplyChannel::Scaffold(_) => {
                unreachable!("ScaffoldTvHierarchy uses reply_scaffold_ok")
            }
            ReplyChannel::EnrichShow(_) | ReplyChannel::EnrichItem(_) => {
                unreachable!("enrich commands use reply_enrich_*_ok")
            }
        }
    }
    fn reply_enrich_show_ok(cmd: WriteCommand, res: EnrichShowFullResult) {
        match Self::extract_reply(cmd) {
            ReplyChannel::EnrichShow(tx) => {
                let _ = tx.send(Ok(res));
            }
            _ => unreachable!("EnrichShowFull routed to ReplyChannel::EnrichShow"),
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
            ReplyChannel::Scaffold(tx) => {
                let _ = tx.send(Ok(map));
            }
            ReplyChannel::Rows(_) => unreachable!("rows command uses reply_ok"),
            ReplyChannel::EnrichShow(_) | ReplyChannel::EnrichItem(_) => {
                unreachable!("enrich commands use reply_enrich_*_ok")
            }
        }
    }
    fn reply_err(cmd: WriteCommand, err: WriteError) {
        match Self::extract_reply(cmd) {
            ReplyChannel::Rows(tx) => {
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
        match Self::extract_reply(cmd) {
            ReplyChannel::Rows(tx) => {
                let _ = tx.send(Err(WriteError::ActorPanicked));
            }
            ReplyChannel::Scaffold(tx) => {
                let _ = tx.send(Err(WriteError::ActorPanicked));
            }
            ReplyChannel::EnrichShow(tx) => {
                let _ = tx.send(Err(WriteError::ActorPanicked));
            }
            ReplyChannel::EnrichItem(tx) => {
                let _ = tx.send(Err(WriteError::ActorPanicked));
            }
        }
    }
    fn extract_reply(cmd: WriteCommand) -> ReplyChannel {
        match cmd {
            WriteCommand::ScaffoldTvHierarchy { reply, .. } => ReplyChannel::Scaffold(reply),
            WriteCommand::EnrichShowFull { reply, .. } => ReplyChannel::EnrichShow(reply),
            WriteCommand::EnrichItemFull { reply, .. } => ReplyChannel::EnrichItem(reply),
            WriteCommand::EnrichItem { reply, .. }
            | WriteCommand::EnrichShow { reply, .. }
            | WriteCommand::ProbeItem { reply, .. }
            | WriteCommand::InsertBatch { reply, .. }
            | WriteCommand::UpdateSizeMtimeBatch { reply, .. }
            | WriteCommand::ClearMissingBatch { reply, .. }
            | WriteCommand::MarkMissingBatch { reply, .. }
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
            | WriteCommand::CreateUserWithProfile { reply, .. }
            | WriteCommand::UpdateUserWithProfile { reply, .. }
            | WriteCommand::GenericInsert { reply, .. }
            | WriteCommand::GenericUpdate { reply, .. }
            | WriteCommand::GenericDelete { reply, .. }
            | WriteCommand::GenericUpsert { reply, .. }
            | WriteCommand::UpsertPlaybackState { reply, .. }
            | WriteCommand::MergeDevices { reply, .. }
            | WriteCommand::RevokeDevice { reply, .. }
            | WriteCommand::OptimizeDatabase { reply, .. }
            | WriteCommand::ReplaceMarkers { reply, .. }
            | WriteCommand::ClearManualMarkers { reply, .. }
            | WriteCommand::UpsertMarkerAnalysis { reply, .. } => ReplyChannel::Rows(reply),
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestPanic { reply, .. } => ReplyChannel::Rows(reply),
        }
    }
}

mod artwork;
mod batch;
mod devices;
mod enrich;
mod generic;
mod linkage;
mod maintenance;
mod markers;
mod playback;
mod probe;
mod scores;
mod sessions;

#[cfg(test)]
mod tests;
