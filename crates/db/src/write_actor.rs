//! Single-writer architecture for SQLite — every write in the application
//! goes through exactly one serial writer; nothing else ever opens a write
//! transaction.
//!
//! See `docs/plans/archive/write-actor.md` for the full design rationale.

use crate::models::{
    album::{self, NewAlbum},
    artist::{self, Artist},
    marker_analysis::{AnalysisStatus, AttemptCountOp},
    media_item::NewMediaItem,
    profile::NewProfile,
    tv_season::{self, TvSeason},
    tv_show::{self, TvShow},
    user::NewUser,
    LibraryType, MarkerKind, MarkerSource, ModelError, NewMarker,
};
use crate::util::normalize_genre_name;
use crate::{
    AlbumId, ArtistId, CompanyId, GenreId, ImageId, ItemId, LibraryId, MediaAudioTrackId,
    MediaItemCastId, MediaItemCompanyId, MediaItemCrewId, MediaItemGenreId, MediaMarkerId,
    MediaMetadataId, MediaSubtitleTrackId, MediaTechnicalInfoId, PersonId, ProfileId,
    ProviderIdRowId, SeasonId, ShowId, TrailerId, UserId,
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
/// `UnboundedSender` is `Clone + Send + Sync` — cloning creates cheap
/// independent handles to the same channel, with no lock contention.
#[derive(Clone, Debug)]
pub struct WriteActorHandle {
    high_prio: mpsc::UnboundedSender<WriteCommand>,
    low_prio: mpsc::UnboundedSender<WriteCommand>,
}

impl WriteActorHandle {
    /// Send a command through the high-priority channel (user actions).
    pub fn send_high(&self, cmd: WriteCommand) -> Result<(), WriteError> {
        self.high_prio.send(cmd).map_err(|_| WriteError::NotRunning)
    }

    /// Send a command through the low-priority channel (background work).
    pub fn send_low(&self, cmd: WriteCommand) -> Result<(), WriteError> {
        self.low_prio.send(cmd).map_err(|_| WriteError::NotRunning)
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
            WritePriority::High => self.send_high(cmd)?,
            WritePriority::Low => self.send_low(cmd)?,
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
            WritePriority::High => self.send_high(cmd)?,
            WritePriority::Low => self.send_low(cmd)?,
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
            WritePriority::High => self.send_high(cmd)?,
            WritePriority::Low => self.send_low(cmd)?,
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
            WritePriority::High => self.send_high(cmd)?,
            WritePriority::Low => self.send_low(cmd)?,
        }
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    /// Send a `DeleteItem` command and await the result.
    pub async fn delete_item(&self, item_id: ItemId) -> Result<(), WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_high(WriteCommand::DeleteItem { item_id, reply: tx })?;
        rx.await.map_err(|_| WriteError::NotRunning)??;
        Ok(())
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
        })?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }
}

// ---------------------------------------------------------------------------
// WriteCommand enum
// ---------------------------------------------------------------------------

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
    ScanSchedules,
    ProviderIds,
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
}

impl TableName {
    fn as_str(&self) -> &'static str {
        match self {
            TableName::MediaItems => "media_items",
            TableName::Libraries => "libraries",
            TableName::Users => "users",
            TableName::Sessions => "sessions",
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
            TableName::ScanSchedules => "scan_schedules",
            TableName::ProviderIds => "provider_ids",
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
    high_prio: mpsc::UnboundedReceiver<WriteCommand>,
    low_prio: mpsc::UnboundedReceiver<WriteCommand>,
    conn: SqliteConnection,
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

        let (high_tx, high_rx) = mpsc::unbounded_channel();
        let (low_tx, low_rx) = mpsc::unbounded_channel();

        let handle = WriteActorHandle {
            high_prio: high_tx,
            low_prio: low_tx,
        };

        let actor = Self {
            high_prio: high_rx,
            low_prio: low_rx,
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
    fn drain_channel(
        batch: &mut Vec<WriteCommand>,
        rx: &mut mpsc::UnboundedReceiver<WriteCommand>,
    ) {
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
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestPanic { .. } => {
                panic!("intentional test panic in WriteActor");
            }
        }
    }

    // ── Command handlers ───────────────────────────────────────────────────

    async fn execute_enrich_item(
        &mut self,
        item_id: ItemId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        needs_review: bool,
    ) -> Result<(), WriteError> {
        // 1. Upsert media_metadata — the classic item path (music + lone TV
        //    episodes; movies route through `EnrichItemFull` on scan).
        //    No-waste D8: writes the same extended NULLABLE columns as the full
        //    path so music inherits them too.
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let backdrop_url = Self::best_backdrop_url(&metadata.images);
        sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, year, runtime, overview, poster_url, \
                  backdrop_url, provider_id, provider, release_date, vote_average, vote_count, \
                  content_rating, needs_review, air_date, still_url, tagline, budget, \
                  revenue, status, original_language, original_country, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                         ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25) \
                 ON CONFLICT(media_item_id) DO UPDATE SET \
                 title = excluded.title, \
                 year = excluded.year, \
                 runtime = excluded.runtime, \
                 overview = excluded.overview, \
                 poster_url = excluded.poster_url, \
                 backdrop_url = excluded.backdrop_url, \
                 provider_id = excluded.provider_id, \
                 provider = excluded.provider, \
                 release_date = excluded.release_date, \
                 vote_average = excluded.vote_average, \
                 vote_count = excluded.vote_count, \
                 content_rating = excluded.content_rating, \
                 needs_review = excluded.needs_review, \
                 air_date = excluded.air_date, still_url = excluded.still_url, \
                 tagline = excluded.tagline, budget = excluded.budget, revenue = excluded.revenue, \
                 status = excluded.status, original_language = excluded.original_language, \
                 original_country = excluded.original_country, updated_at = excluded.updated_at",
        )
        .bind(MediaMetadataId::new())
        .bind(item_id.clone())
        .bind(&metadata.title)
        .bind(metadata.year)
        .bind(metadata.runtime)
        .bind(&metadata.overview)
        .bind(&metadata.poster_url)
        .bind(backdrop_url.as_deref())
        // NFO-derived metadata carries an empty provider id/name — store NULL.
        .bind(non_empty(metadata.provider_id.as_str()))
        .bind(non_empty(metadata.provider.as_str()))
        .bind(&metadata.release_date)
        .bind(metadata.vote_average)
        .bind(metadata.vote_count)
        .bind(metadata.content_rating.as_deref())
        .bind(needs_review)
        .bind(mariner_types::iso_date_to_epoch(
            metadata.release_date.as_deref(),
        )) // air_date ≈ release date.
        // A movie's still_url is meaningless (backdrops live in backdrop_url)
        // and lone episodes have no still on this path — keep it NULL
        // (ADR-068 A5: the old "still_url ≈ backdrop/poster" binding is gone).
        .bind(None::<&str>)
        .bind(metadata.tagline.as_deref())
        .bind(metadata.budget)
        .bind(metadata.revenue)
        .bind(metadata.status.as_deref())
        .bind(metadata.original_language.as_deref())
        .bind(metadata.original_country.as_deref())
        .bind(now)
        .bind(now)
        .execute(&mut self.conn)
        .await?;

        // Artwork variants (ADR-068) — the same single-statement upsert the
        // full path uses; music poster + lone-episode art land here.
        self.insert_images(
            TableName::MediaItemImages,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.images,
        )
        .await?;

        match library_type {
            LibraryType::Tv => {
                self.write_tv_linkage(item_id.clone(), library_id, parsed)
                    .await?;
            }
            LibraryType::Music => {
                self.write_music_linkage(item_id.clone(), metadata, parsed)
                    .await?;
            }
            _ => {}
        }

        // No-waste D8: trailers + provider ids are persisted on the classic
        // path too (music has no registry entity — its ids are skipped; lone
        // TV episodes seed 'episode' rows).
        self.insert_trailers(
            TableName::MediaItemTrailers,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.trailers,
        )
        .await?;
        let entity_type = match library_type {
            LibraryType::Movie => Some("movie"),
            LibraryType::Tv => Some("episode"),
            _ => None,
        };
        if let Some(entity_type) = entity_type {
            self.insert_entity_provider_ids(
                entity_type,
                item_id.as_str(),
                &metadata.provider,
                non_empty(metadata.provider_id.as_str()),
                &metadata.remote_ids,
            )
            .await?;
        }

        self.write_companies(item_id.clone(), &metadata.provider, &metadata.companies)
            .await?;
        self.write_genres(item_id.clone(), &metadata.provider, &metadata.genres)
            .await?;
        self.write_cast(item_id.clone(), &metadata.provider, &metadata.cast)
            .await?;
        self.write_crew(item_id, &metadata.provider, &metadata.crew)
            .await?;

        Ok(())
    }

    async fn execute_enrich_show(
        &mut self,
        show_id: ShowId,
        metadata: &ProviderMetadata,
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        sqlx::query(
            "UPDATE tv_shows SET provider_id = ?2, provider = ?3, \
                 poster_url = ?4, overview = ?5, year = ?6, content_rating = ?7, \
                 updated_at = ?8 WHERE id = ?1",
        )
        .bind(&show_id)
        // NFO-derived metadata carries an empty provider id/name — store NULL
        // (same guard the item paths use; an empty string must never be stored
        // as if it were a real id).
        .bind(non_empty(metadata.provider_id.as_str()))
        .bind(non_empty(metadata.provider.as_str()))
        .bind(metadata.poster_url.as_deref())
        .bind(metadata.overview.as_deref())
        .bind(metadata.year)
        .bind(metadata.content_rating.as_deref())
        .bind(now)
        .execute(&mut self.conn)
        .await?;

        // One batched season lookup — the per-season find in the loop below
        // would be N round trips per show (shows are small, but the actor
        // is the single writer; every query there is serialized).
        let by_number: std::collections::HashMap<i64, TvSeason> =
            tv_season::find_by_show_id(&mut self.conn, show_id.clone())
                .await?
                .into_iter()
                .map(|s| (s.season_number, s))
                .collect();

        for s in &metadata.seasons {
            if let Some(season) = by_number.get(&s.season_number) {
                let now = crate::util::now_secs().map_err(|e| {
                    WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                })?;
                sqlx::query(
                    "UPDATE tv_seasons SET poster_url = ?2, overview = ?3, name = ?4, \
                         updated_at = ?5 WHERE id = ?1",
                )
                .bind(&season.id)
                .bind(s.poster_url.as_deref())
                .bind(s.overview.as_deref())
                .bind(s.name.as_deref())
                .bind(now)
                .execute(&mut self.conn)
                .await?;
            }
        }

        Ok(())
    }

    /// Enrich a TV show AND its full season → episode subtree (phase-3 path).
    ///
    /// In ONE write-actor transaction (the caller batches commands in a txn):
    ///   * updates `tv_shows` with the extended fields,
    ///   * upserts each season's provider ids + returns a season count,
    ///   * matches each embedded episode to a local present file by
    ///     `(season_number, episode_number)` and upserts `media_metadata`
    ///     (NFO/override-preserving: only when absent/fallback/needs_review),
    ///   * records provider ids for the show + each written episode,
    ///   * persists trailers into `media_item_trailers`.
    ///
    /// The write-SQL lives here inside `write_actor.rs` (the grep guard allows
    /// writes only in this file / `activity_feed`).
    async fn execute_enrich_show_full(
        &mut self,
        show_id: ShowId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
    ) -> Result<EnrichShowFullResult, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut result = EnrichShowFullResult::default();

        // 1. Show row (extended columns + provider id + provider).
        let backdrop_url = Self::best_backdrop_url(&metadata.images);
        self.execute_generic_update(
            TableName::TvShows,
            &[
                "provider_id",
                "provider",
                "poster_url",
                "backdrop_url",
                "overview",
                "year",
                "content_rating",
                "updated_at",
                "status",
                "original_language",
                "original_country",
                "first_aired",
                "last_aired",
                "next_aired",
                "average_runtime",
                "slug",
                "score",
                "original_network",
            ],
            &[
                // NFO-origin metadata carries an empty provider id/name — the
                // `non_empty` guard stores NULL instead of an empty-string id
                // (mirrors the item paths; an empty key must never seed the
                // registry).
                SqlValue::opt_text(non_empty(metadata.provider_id.as_str())),
                SqlValue::opt_text(non_empty(metadata.provider.as_str())),
                SqlValue::opt_text(metadata.poster_url.as_deref()),
                SqlValue::opt_text(backdrop_url.as_deref()),
                SqlValue::opt_text(metadata.overview.as_deref()),
                SqlValue::opt_integer(metadata.year),
                SqlValue::opt_text(metadata.content_rating.as_deref()),
                SqlValue::integer(now),
                SqlValue::opt_text(metadata.status.as_deref()),
                SqlValue::opt_text(metadata.original_language.as_deref()),
                SqlValue::opt_text(metadata.original_country.as_deref()),
                SqlValue::opt_integer(mariner_types::iso_date_to_epoch(
                    metadata.first_aired.as_deref(),
                )),
                SqlValue::opt_integer(mariner_types::iso_date_to_epoch(
                    metadata.last_aired.as_deref(),
                )),
                SqlValue::opt_integer(mariner_types::iso_date_to_epoch(
                    metadata.next_aired.as_deref(),
                )),
                SqlValue::opt_integer(metadata.average_runtime),
                SqlValue::opt_text(metadata.slug.as_deref()),
                SqlValue::opt_real(metadata.score),
                SqlValue::opt_text(metadata.networks.first().map(|n| n.name.as_str())),
            ],
            &["id"],
            &[SqlValue::text(show_id.as_str())],
        )
        .await?;
        result.shows_updated = 1;

        // 2. Seasons: update name/poster/overview/year/air_date + record ids.
        let by_number: std::collections::HashMap<i64, TvSeason> =
            tv_season::find_by_show_id(&mut self.conn, show_id.clone())
                .await?
                .into_iter()
                .map(|s| (s.season_number, s))
                .collect();
        for s in &metadata.seasons {
            if let Some(season) = by_number.get(&s.season_number) {
                // Season names must never land NULL: TVDb ships null season
                // names for many shows, and a NULL name flagged the show as
                // unresolved forever. Fall back to "Season N" — mirrors the
                // episode-title "unnamed" marker.
                let season_name = s
                    .name
                    .as_deref()
                    .filter(|n| !n.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Season {}", s.season_number));
                self.execute_generic_update(
                    TableName::TvSeasons,
                    &[
                        "poster_url",
                        "overview",
                        "name",
                        "year",
                        "air_date",
                        "updated_at",
                    ],
                    &[
                        SqlValue::opt_text(s.poster_url.as_deref()),
                        SqlValue::opt_text(s.overview.as_deref()),
                        SqlValue::opt_text(Some(season_name.as_str())),
                        SqlValue::opt_integer(s.year),
                        SqlValue::opt_integer(mariner_types::iso_date_to_epoch(
                            s.air_date.as_deref(),
                        )),
                        SqlValue::integer(now),
                    ],
                    &["id"],
                    &[SqlValue::text(season.id.as_str())],
                )
                .await?;
                result.seasons_updated += 1;

                // Record the season's provider ids (seasons are first-class:
                // same registry capture as shows and episodes).
                self.insert_entity_provider_ids(
                    "season",
                    season.id.as_str(),
                    &metadata.provider,
                    s.provider_id.as_deref(),
                    &s.remote_ids,
                )
                .await?;

                // Persist the season's own trailers (seasons are first-class).
                self.insert_trailers(
                    TableName::TvSeasonTrailers,
                    "season_id",
                    season.id.as_str(),
                    &metadata.provider,
                    &s.trailers,
                )
                .await?;
            }
        }

        // 3. Show provider ids (remote + primary). Direct inserts inside the
        //    actor (can't re-enter via the repo's write-actor handle).
        self.insert_entity_provider_ids(
            "show",
            show_id.as_str(),
            &metadata.provider,
            // `non_empty` guard: an empty provider id must not seed an
            // empty-key registry row (mirrors the item paths).
            non_empty(metadata.provider_id.as_str()),
            &metadata.remote_ids,
        )
        .await?;

        // 4. Episodes: match (season_number, episode_number) → media_items row
        //    in THIS show (falling back to the provider's season-agnostic
        //    `absolute_number` when the exact pair misses — see below), then
        //    upsert media_metadata ONLY when absent/fallback/needs_review
        //    (NFO + overrides preserved).
        //
        //    One batched lookup per show, scoped by `ts.show_id`: two shows in
        //    one library can both have an S1E1, and an unscoped match would
        //    write one show's episode metadata + provider-id rows onto the
        //    other's files. The batch is served by tv_seasons(show_id) + the
        //    (season_id, episode_number) index, so it is O(episodes) — not
        //    O(library items) per episode.
        let local_episodes: std::collections::HashMap<(i64, i64), ItemId> = sqlx::query_as(
            "SELECT ts.season_number, mi.episode_number, mi.id \
             FROM media_items mi JOIN tv_seasons ts ON ts.id = mi.season_id \
             WHERE ts.show_id = ?1 AND mi.library_id = ?2 AND mi.missing_since IS NULL",
        )
        .bind(show_id.clone())
        .bind(library_id.clone())
        .fetch_all(&mut self.conn)
        .await?
        .into_iter()
        .map(|(s, e, id): (i64, i64, String)| {
            let item_id = ItemId::parse_str(&id)?;
            Ok::<_, WriteError>(((s, e), item_id))
        })
        .collect::<Result<_, WriteError>>()?;

        // Exact (season_number, episode_number) → local media_items row. A
        // provider may number episodes differently from the local files
        // (season offsets, specials folded into a numbered season, ...), so
        // an exact miss is not always a missing file: TVDb's season-agnostic
        // `absolute_number` maps onto the 1-based position of the sorted
        // local episode sequence.
        let resolve_local =
            |season: i64, episode: i64| local_episodes.get(&(season, episode)).cloned();

        // Absolute-number fallback, completeness-guarded: the 1-based
        // position is only trustworthy when every season's local episode
        // numbers are exactly 1..=max. A gap (e.g. {1,2,4}) would shift every
        // later position onto the wrong file, so the fallback is disabled
        // entirely for such shows (they keep the D3 WARN + skip below).
        // Season 0 (Specials) is excluded from the sequence entirely —
        // providers' absolute numbering counts regular episodes only, so
        // including specials would shift every later position by the
        // specials count and map provider episodes onto the wrong files.
        let mut local_keys: Vec<(i64, i64)> = local_episodes
            .keys()
            .copied()
            .filter(|(s, _)| *s >= 1)
            .collect();
        local_keys.sort_unstable();
        let absolute_index_complete = {
            let mut by_season: std::collections::HashMap<i64, Vec<i64>> =
                std::collections::HashMap::new();
            for (s, e) in &local_keys {
                by_season.entry(*s).or_default().push(*e);
            }
            by_season.into_values().all(|mut eps| {
                eps.sort_unstable();
                eps.iter().enumerate().all(|(i, e)| *e == i as i64 + 1)
            })
        };
        let resolve_absolute = |ep: &ProviderEpisode| -> Option<ItemId> {
            // 0/None means the provider shipped no absolute number; season 0
            // (specials) episodes are never resolved through the absolute
            // sequence (it excludes them).
            let n = ep.absolute_number?;
            if n < 1 || ep.season_number < 1 {
                return None;
            }
            if !absolute_index_complete {
                return None;
            }
            let (season, episode) = (ep.season_number, ep.episode_number);
            let (local_season, local_episode) = *local_keys.get(n as usize - 1)?;
            // Only a real renumbering counts: the same-numbered pair is the
            // exact-match path (already missed above), so a same pair here
            // would be an index artifact.
            if (local_season, local_episode) == (season, episode) {
                return None;
            }
            tracing::debug!(
                season,
                episode,
                local_season,
                local_episode,
                "enrich_show_full: absolute match: provider S{season}e{episode} -> local S{local_season}e{local_episode}"
            );
            local_episodes.get(&(local_season, local_episode)).cloned()
        };

        for s in &metadata.seasons {
            for ep in &s.episodes {
                let Some(item_id) = resolve_local(ep.season_number, ep.episode_number)
                    .or_else(|| resolve_absolute(ep))
                else {
                    // D3: no local file for this provider episode — skip with a
                    // WARN so a provider/library mismatch is visible instead of
                    // a silent gap in the episode grid.
                    tracing::warn!(
                        season = ep.season_number,
                        episode = ep.episode_number,
                        "enrich_show_full: no local episode file for provider episode — skipped (D3)"
                    );
                    continue;
                };
                if Self::upsert_episode_metadata_guarded(
                    &mut self.conn,
                    item_id.as_str(),
                    &metadata.provider,
                    ep,
                )
                .await?
                {
                    result.episodes_written += 1;
                }

                // Record episode provider ids (provider_id + any remote ids).
                self.insert_entity_provider_ids(
                    "episode",
                    item_id.as_str(),
                    &metadata.provider,
                    ep.provider_id.as_deref(),
                    &ep.remote_ids,
                )
                .await?;

                // Show-level genres + companies attach to every episode
                // (MAR-019 convention: join tables live at the media_item_id
                // level, so a show's tags are duplicated across its episodes —
                // that is how genre/person browse derives show membership).
                // The show's own `characters[]`/`credits` cast+crew are a
                // recorded deferral (ADR-067): no show-level cast/crew join
                // tables exist yet, so the mappers' harvest is not persisted
                // (re-derivable from the episode tags; not silently dropped).
                self.write_genres(item_id.clone(), &metadata.provider, &metadata.genres)
                    .await?;
                self.write_companies(item_id.clone(), &metadata.provider, &metadata.companies)
                    .await?;

                // The episode's still is an artwork variant too (ADR-068) —
                // one row per still, idempotent on (item, kind, url), so the
                // image cache can serve episode stills (Next-Up backdrops).
                if let Some(still) = ep.still_url.as_deref().filter(|s| !s.is_empty()) {
                    let still_image = ProviderImage::new(still, "still");
                    self.insert_images(
                        TableName::MediaItemImages,
                        "media_item_id",
                        item_id.as_str(),
                        &metadata.provider,
                        std::slice::from_ref(&still_image),
                    )
                    .await?;
                }
            }
        }

        // Reverse-direction completeness: local episode files the
        // provider's episode list doesn't cover keep their metadata NULL
        // silently — count and warn once per show (mirrors the per-episode D3
        // warn for provider episodes without a local file).
        let covered: std::collections::HashSet<(i64, i64)> = metadata
            .seasons
            .iter()
            .flat_map(|s| {
                s.episodes
                    .iter()
                    .map(move |ep| (s.season_number, ep.episode_number))
            })
            .collect();
        let unmatched: usize = local_episodes
            .keys()
            .filter(|(s, e)| !covered.contains(&(*s, *e)))
            .count();
        if unmatched > 0 {
            tracing::warn!(
                show_id = %show_id,
                unmatched,
                "enrich_show_full: {unmatched} local episode files have no provider episode — left unenriched"
            );
        }

        // 5. Show-level trailers → `tv_show_trailers` (multi-value, keyed by
        //    show). `media_item_trailers` is per-media-item (movies + episode
        //    files); a show-level trailer has no natural item key, so it gets
        //    its own table keyed by `tv_shows.id`.
        self.insert_trailers(
            TableName::TvShowTrailers,
            "show_id",
            show_id.as_str(),
            &metadata.provider,
            &metadata.trailers,
        )
        .await?;

        // 6. Show-level artwork variants (ADR-068) — poster + backdrop rows
        //    keyed by `tv_shows.id`, same single-statement upsert shape.
        self.insert_images(
            TableName::TvShowImages,
            "show_id",
            show_id.as_str(),
            &metadata.provider,
            &metadata.images,
        )
        .await?;

        Ok(result)
    }

    /// Upsert a single episode's `media_metadata` row, but ONLY when the
    /// existing row is absent / `provider='fallback'` / `needs_review=1` — never
    /// clobber a verified/NFO row or a user override. Returns `true` when a row
    /// was written, `false` when the existing row was preserved.
    ///
    /// One statement: fresh insert when no row exists; on conflict the `WHERE`
    /// guard preserves verified/NFO rows (update skipped, `rows_affected() ==
    /// 0`). The existing row's id is never replaced (overrides keep pointing at
    /// it), and `needs_review` is cleared on write — definitive show-tree data
    /// never needs review.
    async fn upsert_episode_metadata_guarded(
        conn: &mut SqliteConnection,
        item_id: &str,
        provider: &str,
        ep: &ProviderEpisode,
    ) -> Result<bool, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // Providers routinely ship unnamed episodes for non-English series
        // (TVDb `name` is null for many Arabic/Asian shows). The empty title
        // is the canonical "unnamed" marker: the DTO maps it to a null
        // `title` and the UI renders the localized "Episode N" label from
        // `episode_number` — never bake an English display string into the DB
        // (stored titles are content, not chrome; a hardcoded "Episode N"
        // would not follow the UI's locale).

        let r = sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, year, runtime, overview, poster_url, provider, \
                  air_date, still_url, vote_average, vote_count, absolute_number, \
                  finale_type, production_code, episode_type, needs_review, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
                 title=excluded.title, year=excluded.year, runtime=excluded.runtime, \
                 overview=excluded.overview, poster_url=excluded.poster_url, \
                 provider=excluded.provider, needs_review=excluded.needs_review, \
                 air_date=excluded.air_date, \
                 still_url=excluded.still_url, vote_average=excluded.vote_average, \
                 vote_count=excluded.vote_count, absolute_number=excluded.absolute_number, \
                 finale_type=excluded.finale_type, production_code=excluded.production_code, \
                 episode_type=excluded.episode_type, updated_at=excluded.updated_at \
                 WHERE needs_review = 1 OR provider = 'fallback'",
        )
        .bind(MediaMetadataId::new())
        .bind(item_id)
        .bind(ep.name.as_deref().unwrap_or(""))
        .bind(ep.year)
        .bind(ep.runtime)
        .bind(ep.overview.as_deref())
        .bind(ep.still_url.as_deref())
        .bind(provider)
        .bind(mariner_types::iso_date_to_epoch(ep.air_date.as_deref()))
        .bind(ep.still_url.as_deref())
        .bind(ep.vote_average)
        .bind(ep.vote_count)
        .bind(ep.absolute_number)
        .bind(ep.finale_type.as_deref())
        .bind(ep.production_code.as_deref())
        // `episode_type` is the provider's raw label (TMDb `episode_type`,
        // falling back to TVDb `finale_type`) — NULL when neither supplies one
        // (never fabricate a value the provider didn't return).
        .bind(ep.episode_type.as_deref().or(ep.finale_type.as_deref()))
        .bind(false)
        .bind(now)
        .bind(now)
        .execute(conn)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Enrich a single movie/music/episode item with the FULL provider metadata
    /// set (the no-waste path — ADR-067 D8): upsert `media_metadata` with the
    /// extended fields, record provider ids, and persist trailers.
    ///
    /// Runs inside the actor's single-connection transaction like every other
    /// handler — all writes stay in `write_actor.rs` (verify.sh grep guard).
    async fn execute_enrich_item_full(
        &mut self,
        item_id: ItemId,
        metadata: &ProviderMetadata,
        library_type: &LibraryType,
        needs_review: bool,
    ) -> Result<EnrichItemFullResult, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut result = EnrichItemFullResult::default();

        // Registry entity type from the library type (resolved by the service):
        // the provider_ids CHECK allows 'movie' | 'episode' (a lone TV episode);
        // music has no registry entity, so its provider ids are skipped.
        let entity_type: Option<&'static str> = match library_type {
            LibraryType::Movie => Some("movie"),
            LibraryType::Tv => Some("episode"),
            _ => None,
        };

        // 1. Upsert `media_metadata` for the item, merging provider values over
        //    the existing row's nullable extended fields. `ON CONFLICT` on the
        //    standard columns preserves identity; `metadata_overrides` (user
        //    edits) are a separate table and are never touched here. The
        //    `DO UPDATE ... WHERE` guard (M7) mirrors `upsert_episode_metadata_guarded`:
        //    a row is only refreshed when it is absent (plain INSERT), flagged
        //    `needs_review`, or a `fallback` title — never clobber a verified row.
        let backdrop_url = Self::best_backdrop_url(&metadata.images);
        sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, year, runtime, overview, poster_url, \
                  backdrop_url, provider_id, provider, release_date, vote_average, vote_count, \
                  content_rating, needs_review, air_date, still_url, tagline, budget, \
                  revenue, status, original_language, original_country, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                     ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
                 title = excluded.title, year = excluded.year, runtime = excluded.runtime, \
                 overview = excluded.overview, poster_url = excluded.poster_url, \
                 backdrop_url = excluded.backdrop_url, \
                 provider_id = excluded.provider_id, provider = excluded.provider, \
                 release_date = excluded.release_date, vote_average = excluded.vote_average, \
                 vote_count = excluded.vote_count, content_rating = excluded.content_rating, \
                 needs_review = excluded.needs_review, \
                 air_date = excluded.air_date, still_url = excluded.still_url, \
                 tagline = excluded.tagline, budget = excluded.budget, revenue = excluded.revenue, \
                 status = excluded.status, original_language = excluded.original_language, \
                 original_country = excluded.original_country, updated_at = excluded.updated_at \
                 WHERE needs_review = 1 OR provider = 'fallback'",
        )
        .bind(MediaMetadataId::new())
        .bind(item_id.clone())
        .bind(&metadata.title)
        .bind(metadata.year)
        .bind(metadata.runtime)
        .bind(metadata.overview.as_deref())
        .bind(metadata.poster_url.as_deref())
        .bind(backdrop_url.as_deref())
        // NFO-derived metadata carries an empty provider id/name — store NULL
        // rather than a misleading "".
        .bind(non_empty(metadata.provider_id.as_str()))
        .bind(non_empty(metadata.provider.as_str()))
        .bind(metadata.release_date.as_deref())
        .bind(metadata.vote_average)
        .bind(metadata.vote_count)
        .bind(metadata.content_rating.as_deref())
        .bind(needs_review)
        .bind(mariner_types::iso_date_to_epoch(
            metadata.release_date.as_deref(),
        )) // air_date ≈ release date.
        // A movie's still_url is meaningless (backdrops live in backdrop_url)
        // and lone episodes have no still on this path — keep it NULL
        // (ADR-068 A5: the old "still_url ≈ backdrop/poster" binding is gone).
        .bind(None::<&str>)
        .bind(metadata.tagline.as_deref())
        .bind(metadata.budget)
        .bind(metadata.revenue)
        .bind(metadata.status.as_deref())
        .bind(metadata.original_language.as_deref())
        .bind(metadata.original_country.as_deref())
        .bind(now)
        .bind(now)
        .execute(&mut self.conn)
        .await?;
        result.items_written = 1;

        // 1b. Artwork variants (ADR-068) — poster + backdrop rows, idempotent
        //     on (media_item_id, kind, url). Cache state is untouched here.
        self.insert_images(
            TableName::MediaItemImages,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.images,
        )
        .await?;

        // 2. Record provider ids (primary + any cross-provider remote ids).
        //    Music items have no registry entity (provider_ids CHECK), so they
        //    skip this step entirely. NFO metadata has no provider id — nothing
        //    to seed.
        if let Some(entity_type) = entity_type {
            self.insert_entity_provider_ids(
                entity_type,
                item_id.as_str(),
                &metadata.provider,
                non_empty(metadata.provider_id.as_str()),
                &metadata.remote_ids,
            )
            .await?;
        }

        // 3. Trailers are first-class for movies/shows — persist them.
        self.insert_trailers(
            TableName::MediaItemTrailers,
            "media_item_id",
            item_id.as_str(),
            &metadata.provider,
            &metadata.trailers,
        )
        .await?;

        // 4. Genre / cast / crew joins — same enrichment writes as the classic
        //    item path so `EnrichItemFull` is a drop-in superset (no data left
        //    behind when movie libraries route through it).
        self.write_companies(item_id.clone(), &metadata.provider, &metadata.companies)
            .await?;
        self.write_genres(item_id.clone(), &metadata.provider, &metadata.genres)
            .await?;
        self.write_cast(item_id.clone(), &metadata.provider, &metadata.cast)
            .await?;
        self.write_crew(item_id, &metadata.provider, &metadata.crew)
            .await?;

        Ok(result)
    }

    /// Insert an entity's own provider id + remote ids into `provider_ids`.
    /// `entity_type` must be one of the registry CHECK values ('movie' | 'show'
    /// | 'season' | 'episode' | 'person' | 'genre' | 'company'). Direct actor
    /// writes — can't re-enter via the repo's write-actor handle.
    async fn insert_entity_provider_ids(
        &mut self,
        entity_type: &str,
        entity_id: &str,
        provider: &str,
        provider_key: Option<&str>,
        remote_ids: &[ProviderRemoteId],
    ) -> Result<(), WriteError> {
        // Collect every (provider, key) pair — the entity's own canonical key
        // plus each remote id — and write them in ONE multi-row upsert. This
        // runs per show/season/episode/person on the single serial writer, so
        // the per-row form would cost one statement + one clock read per id.
        let mut rows: Vec<(&str, &str)> = Vec::with_capacity(remote_ids.len() + 1);
        if let Some(key) = provider_key {
            rows.push((provider, key));
        }
        for r in remote_ids {
            rows.push((r.source.as_str(), r.id.as_str()));
        }
        if rows.is_empty() {
            return Ok(());
        }
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT INTO provider_ids \
             (id, entity_type, entity_id, provider, provider_key, created_at, updated_at) ",
        );
        qb.push_values(rows.iter(), |mut b, (provider, key)| {
            b.push_bind(ProviderIdRowId::new().to_string())
                .push_bind(entity_type)
                .push_bind(entity_id)
                // Provider SOURCE names are normalized to lowercase at the
                // registry boundary (TVDb "IMDB" vs TMDb "imdb" — D2); keys
                // are NOT normalized (EIDR ids are case-significant).
                .push_bind(provider.to_ascii_lowercase())
                .push_bind(key)
                .push_bind(now)
                .push_bind(now);
        });
        qb.push(
            " ON CONFLICT(entity_type, provider, provider_key) \
             DO UPDATE SET updated_at = excluded.updated_at",
        );
        qb.build().execute(&mut self.conn).await?;
        Ok(())
    }

    /// Upsert provider-returned trailers into one of the three trailer tables
    /// (`media_item_trailers` / `tv_show_trailers` / `tv_season_trailers`) —
    /// they share one column shape; only the owner key column differs. All
    /// entries go in ONE multi-row upsert (conflict on
    /// `(owner, provider, provider_key)`), so a show's whole trailer set is a
    /// single statement on the serial writer rather than one per trailer (M3).
    /// `runtime` has no storage column (dropped).
    async fn insert_trailers(
        &mut self,
        table: TableName,
        owner_column: &str,
        owner_id: &str,
        provider: &str,
        trailers: &[ProviderTrailer],
    ) -> Result<(), WriteError> {
        // Skip entries without any key (a trailer must have a provider id or a
        // resolvable URL to be addressable).
        let entries: Vec<&ProviderTrailer> = trailers
            .iter()
            .filter(|t| t.provider_id.is_some() || t.url.as_deref().is_some_and(|u| !u.is_empty()))
            .collect();
        if entries.is_empty() {
            return Ok(());
        }
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
            "INSERT INTO {} \
             (id, {owner_column}, provider, provider_key, name, url, site, kind, \
              is_official, language, published_at, created_at, updated_at) ",
            table.as_str(),
        ));
        qb.push_values(entries.iter(), |mut b, t| {
            let key = t
                .provider_id
                .as_deref()
                .unwrap_or(t.url.as_deref().unwrap_or(""));
            b.push_bind(TrailerId::new().to_string())
                .push_bind(owner_id)
                .push_bind(provider)
                .push_bind(key)
                .push_bind(t.name.as_deref())
                .push_bind(t.url.as_deref())
                .push_bind(t.site.as_deref())
                .push_bind(t.kind.as_deref())
                .push_bind(t.is_official.map(i64::from))
                .push_bind(t.language.as_deref())
                .push_bind(t.published_at)
                .push_bind(now)
                .push_bind(now);
        });
        qb.push(format!(
            " ON CONFLICT({owner_column}, provider, provider_key) \
             DO UPDATE SET name = excluded.name, url = excluded.url, \
                 site = excluded.site, kind = excluded.kind, \
                 is_official = excluded.is_official, language = excluded.language, \
                 published_at = excluded.published_at, updated_at = excluded.updated_at"
        ));
        qb.build().execute(&mut self.conn).await?;
        Ok(())
    }

    /// Upsert provider-returned image variants into one of the image tables
    /// (`media_item_images` / `tv_show_images` / `tv_season_images` /
    /// `people_images`) — they share one column shape; only the owner key
    /// column differs (ADR-068). All entries go in ONE multi-row upsert
    /// (conflict on `(owner, kind, url)`), so a whole artwork set is a single
    /// statement on the serial writer. Cache state (`content_type` /
    /// `cached_at` / `cached_size`) is deliberately NOT touched here — it
    /// belongs to the image-cache lifecycle, not enrichment.
    async fn insert_images(
        &mut self,
        table: TableName,
        owner_column: &str,
        owner_id: &str,
        provider: &str,
        images: &[ProviderImage],
    ) -> Result<(), WriteError> {
        let rows: Vec<(String, &ProviderImage)> = images
            .iter()
            .map(|img| (owner_id.to_owned(), img))
            .collect();
        self.insert_images_per_owner(table, owner_column, provider, &rows)
            .await
    }

    /// The multi-owner form of [`Self::insert_images`]: each row carries its
    /// own owner id. People headshots need this — one `people_images` row per
    /// distinct person, all in one statement.
    async fn insert_images_per_owner(
        &mut self,
        table: TableName,
        owner_column: &str,
        provider: &str,
        rows: &[(String, &ProviderImage)],
    ) -> Result<(), WriteError> {
        if rows.is_empty() {
            return Ok(());
        }
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
            "INSERT INTO {} \
             (id, {owner_column}, kind, provider, url, width, height, language, score, sort, \
              created_at, updated_at) ",
            table.as_str(),
        ));
        qb.push_values(rows.iter().enumerate(), |mut b, (i, (owner_id, img))| {
            let kind = img.image_type.as_deref().unwrap_or("poster");
            b.push_bind(ImageId::new().to_string())
                .push_bind(owner_id.as_str())
                .push_bind(kind)
                .push_bind(provider)
                .push_bind(&img.url)
                .push_bind(img.width)
                .push_bind(img.height)
                .push_bind(img.language.as_deref())
                .push_bind(img.score)
                .push_bind(i as i64)
                .push_bind(now)
                .push_bind(now);
        });
        // `sort = excluded.sort` re-enumerates the provider order on every
        // harvest — fine today (sort carries no user meaning yet); revisit if
        // it ever becomes a user preference.
        qb.push(format!(
            " ON CONFLICT({owner_column}, kind, url) \
             DO UPDATE SET provider = excluded.provider, \
                 width = excluded.width, height = excluded.height, \
                 language = excluded.language, score = excluded.score, \
                 sort = excluded.sort, updated_at = excluded.updated_at"
        ));
        qb.build().execute(&mut self.conn).await?;
        Ok(())
    }

    /// The best backdrop variant from a provider's image list — highest
    /// scored, then highest-resolution "backdrop" (ADR-068). The poster URL is
    /// written to `poster_url` separately and stays the universal fallback.
    fn best_backdrop_url(images: &[ProviderImage]) -> Option<String> {
        images
            .iter()
            .filter(|i| i.image_type.as_deref() == Some("backdrop"))
            .max_by(|a, b| cmp_optional_f64(a.score, b.score).then(a.width.cmp(&b.width)))
            .map(|i| i.url.clone())
    }

    async fn execute_probe_item(
        &mut self,
        item_id: ItemId,
        probed: &ProbedTechnicalInfo,
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let id = MediaTechnicalInfoId::new();
        sqlx::query(
            "INSERT INTO media_technical_info \
                 (id, media_item_id, container, video_codec, video_profile, \
                  video_pix_fmt, color_transfer, color_primaries, \
                  audio_codec, audio_channels, audio_sample_rate, \
                  resolution_width, resolution_height, duration_seconds, \
                  created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
                 ON CONFLICT(media_item_id) DO UPDATE SET \
                 container = excluded.container, \
                 video_codec = excluded.video_codec, \
                 video_profile = excluded.video_profile, \
                 video_pix_fmt = excluded.video_pix_fmt, \
                 color_transfer = excluded.color_transfer, \
                 color_primaries = excluded.color_primaries, \
                 audio_codec = excluded.audio_codec, \
                 audio_channels = excluded.audio_channels, \
                 audio_sample_rate = excluded.audio_sample_rate, \
                 resolution_width = excluded.resolution_width, \
                 resolution_height = excluded.resolution_height, \
                 duration_seconds = excluded.duration_seconds, \
                 updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(&item_id)
        .bind(&probed.container)
        .bind(&probed.video_codec)
        .bind(&probed.video_profile)
        .bind(&probed.video_pix_fmt)
        .bind(&probed.color_transfer)
        .bind(&probed.color_primaries)
        .bind(&probed.audio_codec)
        .bind(probed.audio_channels)
        .bind(probed.audio_sample_rate)
        .bind(probed.resolution_width)
        .bind(probed.resolution_height)
        .bind(probed.duration_seconds)
        .bind(now)
        .bind(now)
        .execute(&mut self.conn)
        .await?;

        sqlx::query("DELETE FROM media_audio_tracks WHERE media_item_id = ?1")
            .bind(&item_id)
            .execute(&mut self.conn)
            .await?;

        for track in &probed.audio_tracks {
            sqlx::query(
                "INSERT INTO media_audio_tracks \
                     (id, media_item_id, track_index, codec, language, channels, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .bind(MediaAudioTrackId::new())
            .bind(&item_id)
            .bind(track.track_index)
            .bind(&track.codec)
            .bind(&track.language)
            .bind(track.channels)
            .bind(now)
            .execute(&mut self.conn)
            .await?;
        }

        sqlx::query("DELETE FROM media_subtitle_tracks WHERE media_item_id = ?1")
            .bind(&item_id)
            .execute(&mut self.conn)
            .await?;

        for track in &probed.subtitle_tracks {
            sqlx::query(
                "INSERT INTO media_subtitle_tracks \
                     (id, media_item_id, track_index, codec, language, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .bind(MediaSubtitleTrackId::new())
            .bind(&item_id)
            .bind(track.track_index)
            .bind(&track.codec)
            .bind(&track.language)
            .bind(now)
            .execute(&mut self.conn)
            .await?;
        }

        // Embedded markers: replace the whole embedded layer for the item,
        // then insert each chapter, and for classified chapters an
        // intro/credits row derived from it (D-3 provenance). Source-scoped
        // delete keeps detection/manual rows untouched (D-2).
        self.execute_replace_embedded_markers(&item_id, probed, now)
            .await?;

        Ok(())
    }

    /// Replace the item's `embedded` markers from a probe result: every chapter
    /// becomes a `chapter` row; chapters whose title classifies (D-3) also
    /// yield an `intro`/`credits` row pointing back at their chapter row.
    async fn execute_replace_embedded_markers(
        &mut self,
        item_id: &ItemId,
        probed: &ProbedTechnicalInfo,
        now: i64,
    ) -> Result<(), WriteError> {
        sqlx::query("DELETE FROM media_markers WHERE media_item_id = ?1 AND source = 'embedded'")
            .bind(item_id)
            .execute(&mut self.conn)
            .await?;

        for chapter in &probed.chapters {
            let chapter_id = MediaMarkerId::new();
            let classification = classify_chapter(chapter);
            sqlx::query(
                "INSERT INTO media_markers \
                     (id, media_item_id, kind, start_seconds, end_seconds, source, \
                      confidence, derived_from_chapter_id, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )
            .bind(&chapter_id)
            .bind(item_id)
            .bind(MarkerKind::Chapter)
            .bind(chapter.start_seconds)
            .bind(chapter.end_seconds)
            .bind(MarkerSource::Embedded)
            .bind(Option::<f64>::None)
            .bind(Option::<MediaMarkerId>::None)
            .bind(now)
            .bind(now)
            .execute(&mut self.conn)
            .await?;

            if let (Some(kind), Some(end_seconds)) = (classification, chapter.end_seconds) {
                sqlx::query(
                    "INSERT INTO media_markers \
                         (id, media_item_id, kind, start_seconds, end_seconds, source, \
                          confidence, derived_from_chapter_id, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )
                .bind(MediaMarkerId::new())
                .bind(item_id)
                .bind(kind)
                .bind(chapter.start_seconds)
                .bind(end_seconds)
                .bind(MarkerSource::Embedded)
                .bind(0.9)
                .bind(&chapter_id)
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
            }
        }
        Ok(())
    }

    /// Replace one (item, kind, source) marker layer with the given rows
    /// (D-2). Deletes that layer's rows of the kind, then inserts `markers`.
    async fn execute_replace_markers(
        &mut self,
        item_id: ItemId,
        kind: MarkerKind,
        source: MarkerSource,
        markers: &[NewMarker],
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        sqlx::query(
            "DELETE FROM media_markers WHERE media_item_id = ?1 AND kind = ?2 AND source = ?3",
        )
        .bind(&item_id)
        .bind(kind)
        .bind(source)
        .execute(&mut self.conn)
        .await?;

        for marker in markers {
            sqlx::query(
                "INSERT INTO media_markers \
                     (id, media_item_id, kind, start_seconds, end_seconds, source, \
                      confidence, derived_from_chapter_id, detection_method, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )
            .bind(MediaMarkerId::new())
            .bind(&item_id)
            .bind(marker.kind)
            .bind(marker.start_seconds)
            .bind(marker.end_seconds)
            .bind(marker.source)
            .bind(marker.confidence)
            .bind(&marker.derived_from_chapter_id)
            .bind(marker.detection_method)
            .bind(now)
            .bind(now)
            .execute(&mut self.conn)
            .await?;
        }
        Ok(())
    }

    /// Delete every `manual` row of the kind — restoring the automatic
    /// (embedded/detection) markers without touching them (D-2).
    async fn execute_clear_manual_markers(
        &mut self,
        item_id: ItemId,
        kind: MarkerKind,
    ) -> Result<(), WriteError> {
        sqlx::query(
            "DELETE FROM media_markers WHERE media_item_id = ?1 AND kind = ?2 AND source = 'manual'",
        )
        .bind(&item_id)
        .bind(kind)
        .execute(&mut self.conn)
        .await?;
        Ok(())
    }

    /// Upsert the per-(show, season) analysis record (D-7). `attempt_count`
    /// semantics are decided by the caller via [`AttemptCountOp`]: `Bump`
    /// resolves the CURRENT stored value here (single-writer actor, so two
    /// concurrent failures can never both read the same count); `Preserve`
    /// keeps it; `Reset` writes 0.
    #[allow(clippy::too_many_arguments)]
    async fn execute_upsert_marker_analysis(
        &mut self,
        show_id: &ShowId,
        season_id: &SeasonId,
        status: AnalysisStatus,
        episode_set_hash: &str,
        episode_count: i64,
        algorithm_version: i64,
        intro_found: bool,
        credits_found: bool,
        last_error: Option<&str>,
        analyzed_at: Option<i64>,
        attempt_count: AttemptCountOp,
        now: i64,
    ) -> Result<(), WriteError> {
        // attempt_count needs the CURRENT stored value for Preserve/Bump —
        // resolve it before the upsert (single-writer actor, so no race).
        let stored_attempts: Option<i64> =
            sqlx::query_as("SELECT attempt_count FROM marker_analysis WHERE season_id = ?1")
                .bind(season_id)
                .fetch_optional(&mut self.conn)
                .await?
                .map(|(n,)| n);
        let attempt_count = match attempt_count {
            AttemptCountOp::Reset => 0,
            AttemptCountOp::Preserve => stored_attempts.unwrap_or(0),
            AttemptCountOp::Bump => stored_attempts.unwrap_or(0) + 1,
        };

        sqlx::query(
            "INSERT INTO marker_analysis \
                 (show_id, season_id, status, episode_set_hash, episode_count, \
                  algorithm_version, intro_found, credits_found, last_error, \
                  attempt_count, analyzed_at, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
                 ON CONFLICT(show_id, season_id) DO UPDATE SET \
                 status = excluded.status, \
                 episode_set_hash = excluded.episode_set_hash, \
                 episode_count = excluded.episode_count, \
                 algorithm_version = excluded.algorithm_version, \
                 intro_found = excluded.intro_found, \
                 credits_found = excluded.credits_found, \
                 last_error = excluded.last_error, \
                 attempt_count = excluded.attempt_count, \
                 analyzed_at = excluded.analyzed_at, \
                 updated_at = excluded.updated_at",
        )
        .bind(show_id)
        .bind(season_id)
        .bind(status)
        .bind(episode_set_hash)
        .bind(episode_count)
        .bind(algorithm_version)
        .bind(intro_found)
        .bind(credits_found)
        .bind(last_error)
        .bind(attempt_count)
        .bind(analyzed_at)
        .bind(now)
        .bind(now)
        .execute(&mut self.conn)
        .await?;
        Ok(())
    }

    async fn execute_insert_batch(&mut self, items: &[NewMediaItem]) -> Result<u64, WriteError> {
        if items.is_empty() {
            return Ok(0);
        }

        use sqlx::QueryBuilder;
        const CHUNK_SIZE: usize = 500;

        let mut total_inserted: u64 = 0;
        for chunk in items.chunks(CHUNK_SIZE) {
            let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT OR IGNORE INTO media_items \
                     (id, library_id, path, size, mtime, created_at, updated_at, \
                      season_id, episode_number, album_id, track_number) ",
            );

            qb.push_values(chunk, |mut b, item| {
                b.push_bind(ItemId::new())
                    .push_bind(item.library_id())
                    .push_bind(item.path())
                    .push_bind(item.size())
                    .push_bind(item.mtime())
                    .push_bind(item.created_at())
                    .push_bind(item.updated_at())
                    .push_bind(item.season_id())
                    .push_bind(item.episode_number())
                    .push_bind(item.album_id())
                    .push_bind(item.track_number());
            });

            let r = qb.build().execute(&mut self.conn).await?;
            total_inserted += r.rows_affected();
        }

        Ok(total_inserted)
    }

    async fn execute_update_size_mtime_batch(
        &mut self,
        updates: &[(ItemId, i64, i64)],
    ) -> Result<(), WriteError> {
        if updates.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        const CHUNK_SIZE: usize = 500;
        for chunk in updates.chunks(CHUNK_SIZE) {
            let mut qb =
                sqlx::QueryBuilder::<sqlx::Sqlite>::new("UPDATE media_items SET size = CASE id ");
            for (id, size, _) in chunk {
                qb.push(" WHEN ");
                qb.push_bind(id.clone());
                qb.push(" THEN ");
                qb.push_bind(*size);
            }
            qb.push(" END, mtime = CASE id ");
            for (id, _, mtime) in chunk {
                qb.push(" WHEN ");
                qb.push_bind(id.clone());
                qb.push(" THEN ");
                qb.push_bind(*mtime);
            }
            qb.push(" END, updated_at = ");
            qb.push_bind(now);
            qb.push(" WHERE id IN (");
            let mut sep = qb.separated(", ");
            for (id, _, _) in chunk {
                sep.push_bind(id.clone());
            }
            sep.push_unseparated(")");
            qb.build().execute(&mut self.conn).await?;
        }
        Ok(())
    }

    async fn execute_clear_missing_batch(&mut self, item_ids: &[ItemId]) -> Result<(), WriteError> {
        if item_ids.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        const CHUNK_SIZE: usize = 500;
        for chunk in item_ids.chunks(CHUNK_SIZE) {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "UPDATE media_items SET missing_since = NULL, updated_at = ",
            );
            qb.push_bind(now);
            qb.push(" WHERE id IN (");
            let mut sep = qb.separated(", ");
            for id in chunk {
                sep.push_bind(id.clone());
            }
            sep.push_unseparated(")");
            qb.build().execute(&mut self.conn).await?;
        }
        Ok(())
    }

    async fn execute_mark_missing_batch(
        &mut self,
        item_ids: &[ItemId],
        missing_since: i64,
    ) -> Result<(), WriteError> {
        if item_ids.is_empty() {
            return Ok(());
        }

        const CHUNK_SIZE: usize = 500;
        for chunk in item_ids.chunks(CHUNK_SIZE) {
            let mut qb =
                sqlx::QueryBuilder::<sqlx::Sqlite>::new("UPDATE media_items SET missing_since = ");
            qb.push_bind(missing_since);
            qb.push(", updated_at = ");
            qb.push_bind(missing_since);
            qb.push(" WHERE id IN (");
            let mut sep = qb.separated(", ");
            for id in chunk {
                sep.push_bind(id.clone());
            }
            sep.push_unseparated(")");
            qb.build().execute(&mut self.conn).await?;
        }
        Ok(())
    }

    /// Activate a session's PIN override: set `pin_override_expires_at` to the
    /// session's own `expires_at`, scoping the override to the remaining
    /// session lifetime. Returns rows affected — `0` means the session is
    /// missing or already expired.
    async fn execute_activate_pin_override(&mut self, token: &str) -> Result<u64, WriteError> {
        let r = sqlx::query(
            "UPDATE sessions \
                SET pin_override_expires_at = expires_at \
              WHERE token = ?1 AND expires_at > unixepoch()",
        )
        .bind(token)
        .execute(&mut self.conn)
        .await?;
        Ok(r.rows_affected())
    }

    /// Delete every expired session. Returns the number of rows removed.
    async fn execute_delete_expired_sessions(&mut self) -> Result<u64, WriteError> {
        let r = sqlx::query("DELETE FROM sessions WHERE expires_at <= unixepoch()")
            .execute(&mut self.conn)
            .await?;
        Ok(r.rows_affected())
    }

    /// Revoke every session except the caller's own token — the admin mass
    /// sign-out on the settings page. Returns the number of rows removed.
    async fn execute_delete_all_sessions_except(
        &mut self,
        keep_token: &str,
    ) -> Result<u64, WriteError> {
        let r = sqlx::query("DELETE FROM sessions WHERE token != ?1")
            .bind(keep_token)
            .execute(&mut self.conn)
            .await?;
        Ok(r.rows_affected())
    }

    /// Revoke every session of one user except `keep_token` — the self-service
    /// password change. Scoped by `user_id`, so it never touches another
    /// account's sessions.
    async fn execute_delete_user_sessions_except(
        &mut self,
        user_id: &UserId,
        keep_token: &str,
    ) -> Result<u64, WriteError> {
        let r = sqlx::query("DELETE FROM sessions WHERE user_id = ?1 AND token != ?2")
            .bind(user_id)
            .bind(keep_token)
            .execute(&mut self.conn)
            .await?;
        Ok(r.rows_affected())
    }

    /// Delete a library and every database row that references it or its
    /// media items, in FK order. Mirrors `library::delete_cascade`.
    async fn execute_delete_library(&mut self, library_id: &LibraryId) -> Result<(), WriteError> {
        let statements = [
            // provider_ids has no SQL FK (polymorphic entity_id, ADI-001/ADR-067):
            // delete its rows for every item/show/season in the library here.
            "DELETE FROM provider_ids WHERE entity_id IN \
                 (SELECT id FROM media_items WHERE library_id = ?1) \
                 OR entity_id IN (SELECT id FROM tv_shows WHERE library_id = ?1) \
                 OR entity_id IN (SELECT id FROM tv_seasons \
                    WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1))",
            "DELETE FROM share_tokens WHERE library_id = ?1 \
                 OR item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM metadata_overrides \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_item_trailers \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_item_images \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_metadata \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_items WHERE library_id = ?1",
            "DELETE FROM tv_season_trailers \
                 WHERE season_id IN (SELECT ts.id FROM tv_seasons ts \
                    JOIN tv_shows s ON s.id = ts.show_id WHERE s.library_id = ?1)",
            "DELETE FROM tv_season_images \
                 WHERE season_id IN (SELECT ts.id FROM tv_seasons ts \
                    JOIN tv_shows s ON s.id = ts.show_id WHERE s.library_id = ?1)",
            "DELETE FROM tv_seasons \
                 WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1)",
            "DELETE FROM tv_show_trailers \
                 WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1)",
            "DELETE FROM tv_show_images \
                 WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1)",
            "DELETE FROM tv_shows WHERE library_id = ?1",
            "DELETE FROM libraries WHERE id = ?1",
        ];

        for statement in statements {
            sqlx::query(statement)
                .bind(library_id.clone())
                .execute(&mut self.conn)
                .await?;
        }
        Ok(())
    }

    /// Delete a single media item and every database row that references it,
    /// in FK order, inside one transaction.
    ///
    /// Most item-scoped FKs are `ON DELETE RESTRICT` (initial schema +
    /// MAR-036), so the RESTRICT rows must go first, in dependency order:
    /// `share_tokens` (item scope), `metadata_overrides`, `media_metadata`,
    /// then the `media_items` row itself — its CASCADE children
    /// (favorites, playback_state, collection_items, genres, cast/crew,
    /// technical info + tracks, subtitles, trickplay, downloads) clear
    /// themselves. Media files on disk are never touched here — the caller
    /// removes server-owned caches.
    async fn execute_delete_item(&mut self, item_id: &ItemId) -> Result<(), WriteError> {
        let statements = [
            // provider_ids is polymorphic (no FK): an item is a movie or an
            // episode, so clear both entity types (ADI-001/ADR-067).
            "DELETE FROM provider_ids WHERE entity_type IN ('movie','episode') AND entity_id = ?1",
            "DELETE FROM share_tokens WHERE item_id = ?1",
            "DELETE FROM metadata_overrides WHERE media_item_id = ?1",
            "DELETE FROM media_item_trailers WHERE media_item_id = ?1",
            "DELETE FROM media_item_images WHERE media_item_id = ?1",
            "DELETE FROM media_metadata WHERE media_item_id = ?1",
            "DELETE FROM media_items WHERE id = ?1",
        ];

        for statement in statements {
            sqlx::query(statement)
                .bind(item_id.clone())
                .execute(&mut self.conn)
                .await?;
        }
        Ok(())
    }

    /// Scaffold `tv_shows` and `tv_seasons` from parsed TV filenames (scan
    /// phase 1.5), returning a `(normalized_title, season_number) → SeasonId`
    /// map so the scanner can stamp `season_id` onto new media items. This is
    /// a find-or-insert across two tables that must be atomic (D3), hence a
    /// dedicated command rather than generic commands.
    async fn execute_scaffold_tv_hierarchy(
        &mut self,
        library_id: &LibraryId,
        entries: &[(String, i64, String)],
    ) -> Result<ScaffoldMap, WriteError> {
        let mut map: ScaffoldMap = std::collections::HashMap::new();
        let mut created_shows: std::collections::HashMap<String, ShowId> =
            std::collections::HashMap::new();
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        for (normalized_title, season_num, original_title) in entries {
            let show_id = if let Some(id) = created_shows.get(normalized_title) {
                id.clone()
            } else if let Some(existing) = tv_show::find_by_title_and_library(
                &mut self.conn,
                normalized_title,
                library_id.clone(),
            )
            .await?
            {
                let id = existing.id;
                created_shows.insert(normalized_title.clone(), id.clone());
                id
            } else {
                let id = ShowId::new();
                sqlx::query(
                    "INSERT INTO tv_shows (id, library_id, title, provider_id, provider, \
                         poster_url, overview, year, content_rating, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, NULL, ?6, ?7)",
                )
                .bind(&id)
                .bind(library_id)
                .bind(original_title)
                .bind(None::<&str>)
                .bind(None::<&str>)
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
                created_shows.insert(normalized_title.clone(), id.clone());
                id
            };

            let sid = if let Some(s) = tv_season::find_by_show_id_and_season_number(
                &mut self.conn,
                show_id.clone(),
                *season_num,
            )
            .await?
            {
                s.id
            } else {
                let season_id = SeasonId::new();
                sqlx::query(
                    "INSERT INTO tv_seasons (id, show_id, season_number, provider_id, \
                         poster_url, overview, name, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, NULL, NULL, NULL, ?5, ?6)",
                )
                .bind(&season_id)
                .bind(&show_id)
                .bind(*season_num)
                .bind(None::<&str>)
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
                season_id
            };
            map.insert((normalized_title.clone(), *season_num), sid);
        }

        Ok(map)
    }

    async fn execute_create_user_with_profile(
        &mut self,
        user: &NewUser,
        profile: &NewProfile,
        profile_id: &ProfileId,
    ) -> Result<u64, WriteError> {
        let is_admin: i64 = if user.is_admin { 1 } else { 0 };
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, display_name, is_admin, \
                 created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(&profile.user_id)
        .bind(&user.username)
        .bind(&user.password_hash)
        .bind(user.display_name.as_deref())
        .bind(is_admin)
        .bind(user.created_at)
        .bind(user.updated_at)
        .execute(&mut self.conn)
        .await?;

        sqlx::query(
            "INSERT INTO profiles (id, user_id, display_name, kind, avatar_key, \
                 max_content_rating, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .bind(profile_id)
        .bind(&profile.user_id)
        .bind(&profile.display_name)
        .bind(profile.kind.as_str())
        .bind(profile.avatar_key.as_deref())
        .bind(profile.max_content_rating.as_deref())
        .bind(profile.created_at)
        .bind(profile.updated_at)
        .execute(&mut self.conn)
        .await?;

        Ok(2)
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_update_user_with_profile(
        &mut self,
        user_id: &UserId,
        display_name: Option<&str>,
        is_admin: bool,
        pin_hash: Option<&str>,
        profile_id: &ProfileId,
        profile_display_name: &str,
        profile_kind: ProfileKind,
        profile_avatar_key: Option<&str>,
        profile_max_content_rating: Option<&str>,
    ) -> Result<u64, WriteError> {
        let is_admin: i64 = if is_admin { 1 } else { 0 };
        let now = crate::util::now_secs()?;

        let users = sqlx::query(
            "UPDATE users SET display_name = ?1, is_admin = ?2, pin_hash = ?3, updated_at = ?4 \
             WHERE id = ?5",
        )
        .bind(display_name)
        .bind(is_admin)
        .bind(pin_hash)
        .bind(now)
        .bind(user_id)
        .execute(&mut self.conn)
        .await?;
        if users.rows_affected() == 0 {
            return Err(WriteError::Repository(ModelError::UserNotFound(
                user_id.to_string(),
            )));
        }

        let profiles = sqlx::query(
            "UPDATE profiles SET display_name = ?1, kind = ?2, avatar_key = ?3, \
                 max_content_rating = ?4, updated_at = ?5 \
             WHERE id = ?6",
        )
        .bind(profile_display_name)
        .bind(profile_kind.as_str())
        .bind(profile_avatar_key)
        .bind(profile_max_content_rating)
        .bind(now)
        .bind(profile_id)
        .execute(&mut self.conn)
        .await?;
        if profiles.rows_affected() == 0 {
            return Err(WriteError::Repository(ModelError::ProfileNotFound(
                profile_id.to_string(),
            )));
        }

        Ok(2)
    }

    // ── Generic single-table commands ─────────────────────────────────────

    /// Push a `SqlValue` as a bind parameter on a `QueryBuilder`.
    /// `push_bind` adds both the `?` placeholder and the value.
    fn bind_value(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, v: &SqlValue) {
        match v {
            SqlValue::Text(s) => qb.push_bind(s.as_str()),
            SqlValue::Integer(i) => qb.push_bind(*i),
            SqlValue::Null => qb.push_bind(None::<&str>),
            SqlValue::Real(f) => qb.push_bind(*f),
        };
    }

    async fn execute_generic_insert(
        &mut self,
        table: TableName,
        columns: &[&str],
        values: &[SqlValue],
    ) -> Result<u64, WriteError> {
        if columns.len() != values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "insert into {} has {} columns but {} values",
                table.as_str(),
                columns.len(),
                values.len()
            )));
        }
        if columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "insert into {} requires at least one column",
                table.as_str()
            )));
        }
        let mut qb = sqlx::QueryBuilder::new(format!("INSERT INTO {} (", table.as_str()));
        let mut sep = qb.separated(", ");
        for col in columns {
            sep.push(*col);
        }
        sep.push_unseparated(") VALUES (");
        let mut vsep = qb.separated(", ");
        for v in values {
            match v {
                SqlValue::Text(s) => vsep.push_bind(s.as_str()),
                SqlValue::Integer(i) => vsep.push_bind(*i),
                SqlValue::Null => vsep.push_bind(None::<&str>),
                SqlValue::Real(f) => vsep.push_bind(*f),
            };
        }
        vsep.push_unseparated(")");
        let r = qb.build().execute(&mut self.conn).await?;
        Ok(r.rows_affected())
    }

    async fn execute_generic_update(
        &mut self,
        table: TableName,
        set_columns: &[&str],
        set_values: &[SqlValue],
        filter_columns: &[&str],
        filter_values: &[SqlValue],
    ) -> Result<u64, WriteError> {
        if set_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "update {} requires at least one set column",
                table.as_str()
            )));
        }
        if set_columns.len() != set_values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "update {} has {} set columns but {} set values",
                table.as_str(),
                set_columns.len(),
                set_values.len()
            )));
        }
        if filter_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "update {} requires at least one filter column",
                table.as_str()
            )));
        }
        if filter_columns.len() != filter_values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "update {} has {} filter columns but {} filter values",
                table.as_str(),
                filter_columns.len(),
                filter_values.len()
            )));
        }

        let mut qb = sqlx::QueryBuilder::new(format!("UPDATE {} SET ", table.as_str()));
        for (i, (col, val)) in set_columns.iter().zip(set_values).enumerate() {
            if i > 0 {
                qb.push(", ");
            }
            qb.push(format_args!("{col} = "));
            Self::bind_value(&mut qb, val);
        }
        qb.push(" WHERE ");
        for (i, (col, val)) in filter_columns.iter().zip(filter_values).enumerate() {
            if i > 0 {
                qb.push(" AND ");
            }
            qb.push(format_args!("{col} = "));
            Self::bind_value(&mut qb, val);
        }
        let r = qb.build().execute(&mut self.conn).await?;
        Ok(r.rows_affected())
    }

    async fn execute_generic_delete(
        &mut self,
        table: TableName,
        filter_columns: &[&str],
        filter_values: &[SqlValue],
    ) -> Result<u64, WriteError> {
        if filter_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "delete from {} requires at least one filter column",
                table.as_str()
            )));
        }
        if filter_columns.len() != filter_values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "delete from {} has {} filter columns but {} filter values",
                table.as_str(),
                filter_columns.len(),
                filter_values.len()
            )));
        }

        let mut qb = sqlx::QueryBuilder::new(format!("DELETE FROM {} WHERE ", table.as_str()));
        for (i, (col, val)) in filter_columns.iter().zip(filter_values).enumerate() {
            if i > 0 {
                qb.push(" AND ");
            }
            qb.push(format_args!("{col} = "));
            Self::bind_value(&mut qb, val);
        }
        let r = qb.build().execute(&mut self.conn).await?;
        Ok(r.rows_affected())
    }

    async fn execute_generic_upsert(
        &mut self,
        table: TableName,
        columns: &[&str],
        values: &[SqlValue],
        conflict_columns: &[&str],
        update_columns: &[&str],
    ) -> Result<u64, WriteError> {
        if columns.len() != values.len() {
            return Err(WriteError::InvalidCommand(format!(
                "upsert into {} has {} columns but {} values",
                table.as_str(),
                columns.len(),
                values.len()
            )));
        }
        if conflict_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "upsert into {} requires at least one conflict column",
                table.as_str()
            )));
        }
        if update_columns.is_empty() {
            return Err(WriteError::InvalidCommand(format!(
                "upsert into {} requires at least one update column",
                table.as_str()
            )));
        }

        let mut qb = sqlx::QueryBuilder::new(format!("INSERT INTO {} (", table.as_str()));
        let mut sep = qb.separated(", ");
        for col in columns {
            sep.push(*col);
        }
        sep.push_unseparated(") VALUES (");
        let mut vsep = qb.separated(", ");
        for v in values {
            match v {
                SqlValue::Text(s) => vsep.push_bind(s.as_str()),
                SqlValue::Integer(i) => vsep.push_bind(*i),
                SqlValue::Null => vsep.push_bind(None::<&str>),
                SqlValue::Real(f) => vsep.push_bind(*f),
            };
        }
        vsep.push_unseparated(") ON CONFLICT(");
        let mut csep = qb.separated(", ");
        for col in conflict_columns {
            csep.push(*col);
        }
        csep.push_unseparated(") DO UPDATE SET ");
        let mut usep = qb.separated(", ");
        for col in update_columns {
            usep.push(format_args!("{col} = excluded.{col}"));
        }
        let r = qb.build().execute(&mut self.conn).await?;
        Ok(r.rows_affected())
    }

    // ── Enrichment helpers ─────────────────────────────────────────────────

    async fn write_tv_linkage(
        &mut self,
        item_id: ItemId,
        library_id: LibraryId,
        parsed: &ParsedFilename,
    ) -> Result<(), WriteError> {
        let show_name = mariner_types::normalize_name(&parsed.title);

        let show = match tv_show::find_by_title_and_library(
            &mut self.conn,
            &show_name,
            library_id.clone(),
        )
        .await?
        {
            Some(s) => s,
            None => {
                let now = crate::util::now_secs().map_err(|e| {
                    WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                })?;
                let id = ShowId::new();
                sqlx::query(
                    "INSERT INTO tv_shows (id, library_id, title, provider_id, provider, \
                         poster_url, overview, year, content_rating, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, NULL, ?6, ?7)",
                )
                .bind(&id)
                .bind(&library_id)
                .bind(&parsed.title)
                .bind(None::<&str>)
                .bind(None::<&str>)
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
                TvShow {
                    id,
                    library_id,
                    title: parsed.title.clone(),
                    provider_id: None,
                    provider: None,
                    poster_url: None,
                    backdrop_url: None,
                    overview: None,
                    year: None,
                    content_rating: None,
                    status: None,
                    original_language: None,
                    original_country: None,
                    original_network: None,
                    first_aired: None,
                    last_aired: None,
                    next_aired: None,
                    average_runtime: None,
                    score: None,
                    created_at: now,
                    updated_at: now,
                }
            }
        };

        if let Some(season_number) = parsed.season {
            let season = match tv_season::find_by_show_id_and_season_number(
                &mut self.conn,
                show.id.clone(),
                season_number,
            )
            .await?
            {
                Some(s) => s,
                None => {
                    let now = crate::util::now_secs().map_err(|e| {
                        WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                    })?;
                    let season_id = SeasonId::new();
                    sqlx::query(
                        "INSERT INTO tv_seasons (id, show_id, season_number, provider_id, \
                             poster_url, overview, name, created_at, updated_at) \
                             VALUES (?1, ?2, ?3, ?4, NULL, NULL, NULL, ?5, ?6)",
                    )
                    .bind(&season_id)
                    .bind(show.id.clone())
                    .bind(season_number)
                    .bind(None::<&str>)
                    .bind(now)
                    .bind(now)
                    .execute(&mut self.conn)
                    .await?;
                    TvSeason {
                        id: season_id,
                        show_id: show.id.clone(),
                        season_number,
                        provider_id: None,
                        poster_url: None,
                        backdrop_url: None,
                        overview: None,
                        name: None,
                        year: None,
                        air_date: None,
                        created_at: now,
                        updated_at: now,
                    }
                }
            };

            for &episode_number in &parsed.episodes {
                let now = crate::util::now_secs().map_err(|e| {
                    WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                })?;
                // Inline link_to_season — the actor doesn't create nested transactions.
                sqlx::query(
                    "UPDATE media_items SET season_id = ?1, episode_number = ?2, updated_at = ?3 WHERE id = ?4",
                )
                .bind(season.id.clone())
                .bind(episode_number)
                .bind(now)
                .bind(item_id.clone())
                .execute(&mut self.conn)
                .await?;
            }
        }

        Ok(())
    }

    async fn write_music_linkage(
        &mut self,
        item_id: ItemId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
    ) -> Result<(), WriteError> {
        let artist_name: Option<String> = metadata
            .artist_credits
            .first()
            .map(|a| mariner_types::normalize_name(&a.name))
            .or_else(|| {
                parsed
                    .artist_hint
                    .as_ref()
                    .map(|n| mariner_types::normalize_name(n))
            });

        let Some(artist_name) = artist_name else {
            return Ok(());
        };

        let artist = match artist::find_by_name_case_insensitive(&mut self.conn, &artist_name)
            .await?
        {
            Some(a) => a,
            None => {
                let now = crate::util::now_secs().map_err(|e| {
                    WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                })?;
                let provider_id = metadata
                    .artist_credits
                    .first()
                    .and_then(|a| a.provider_id.clone());
                let id = ArtistId::new();
                sqlx::query(
                        "INSERT INTO artists (id, name, provider_id, provider, created_at, updated_at) \
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    )
                    .bind(&id)
                    .bind(&artist_name)
                    .bind(provider_id.as_deref())
                    .bind(Some(metadata.provider.as_str()))
                    .bind(now)
                    .bind(now)
                    .execute(&mut self.conn)
                    .await?;
                Artist {
                    id,
                    name: artist_name,
                    provider_id,
                    provider: Some(metadata.provider.clone()),
                    created_at: now,
                    updated_at: now,
                }
            }
        };

        let album_title = match &parsed.album_hint {
            Some(hint) => mariner_types::normalize_name(hint),
            None => return Ok(()),
        };

        let album = match album::find_by_artist_id_and_title(
            &mut self.conn,
            artist.id.clone(),
            &album_title,
        )
        .await?
        {
            Some(a) => a,
            None => {
                let now = crate::util::now_secs().map_err(|e| {
                    WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                })?;
                let album = NewAlbum::builder()
                    .artist_id(artist.id.clone())
                    .title(album_title)
                    .year(metadata.year)
                    .provider_id(None)
                    .created_at(now)
                    .updated_at(now)
                    .build()
                    .map_err(WriteError::Repository)?;
                // Inline album insert — the actor doesn't create nested transactions.
                let album_id = AlbumId::new();
                sqlx::query(
                    "INSERT INTO albums (id, artist_id, title, year, provider_id, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )
                .bind(&album_id)
                .bind(album.artist_id())
                .bind(album.title())
                .bind(album.year())
                .bind(album.provider_id())
                .bind(album.created_at())
                .bind(album.updated_at())
                .execute(&mut self.conn)
                .await?;
                // Return a simple struct with the id for further use.
                crate::models::album::Album {
                    id: album_id,
                    artist_id: album.artist_id().clone(),
                    title: album.title().to_string(),
                    year: album.year(),
                    provider_id: album.provider_id().map(|s| s.to_string()),
                    created_at: album.created_at(),
                    updated_at: album.updated_at(),
                }
            }
        };

        if let Some(track_number) = parsed.track_number {
            let now = crate::util::now_secs()
                .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
            // Inline link_to_album — the actor doesn't create nested transactions.
            sqlx::query(
                "UPDATE media_items SET album_id = ?1, track_number = ?2, updated_at = ?3 WHERE id = ?4",
            )
            .bind(album.id.clone())
            .bind(track_number)
            .bind(now)
            .bind(&item_id)
            .execute(&mut self.conn)
            .await?;
        }

        Ok(())
    }

    /// Write a movie/episode's genre tags, reconciling each genre to a `genres`
    /// row **by provider id** (id-first, then new) and recording observed genre
    /// provider ids in `provider_ids`. TMDb/TVDb use different genre numberings
    /// so cross-provider id-changing is rare — but same-provider id-reuse and
    /// per-provider id provenance still apply. When id-first misses, the
    /// normalized name ([`normalize_genre_name`]) dedups cross-provider
    /// spellings ("Science Fiction" ≡ "Science-Fiction") onto one row.
    async fn write_genres(
        &mut self,
        item_id: ItemId,
        provider: &str,
        genres: &[ProviderGenre],
    ) -> Result<(), WriteError> {
        self.execute_generic_delete(
            TableName::GenreTags,
            &["media_item_id"],
            &[SqlValue::text(item_id.as_str())],
        )
        .await?;

        if genres.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let members: Vec<GenreMember<'_>> = genres
            .iter()
            .map(|g| (g.name.as_str(), g.provider_id.as_deref(), &g.remote_ids[..]))
            .collect();
        let genre_ids = self.reconcile_genres(provider, &members).await?;

        // Tag the item in a single multi-row statement.
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_genres \
                 (id, media_item_id, genre_id, created_at) ",
        );
        qb.push_values(genre_ids.iter(), |mut b, genre_id| {
            b.push_bind(MediaItemGenreId::new())
                .push_bind(item_id.clone())
                .push_bind(genre_id.clone())
                .push_bind(now);
        });
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }

    /// Write a movie/episode's cast credits, reconciling each person to a
    /// `people` row **by provider id** (id-first, then new) and recording every
    /// observed person id in `provider_ids`. Re-runs of the same provider or a
    /// different provider carrying the same IMDb id reuse the same person row.
    async fn write_cast(
        &mut self,
        item_id: ItemId,
        provider: &str,
        cast: &[ProviderCastMember],
    ) -> Result<(), WriteError> {
        self.execute_generic_delete(
            TableName::MediaItemCast,
            &["media_item_id"],
            &[SqlValue::text(item_id.as_str())],
        )
        .await?;

        if cast.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // Reconcile each cast member to a person id (id-first, then new),
        // preserving member order so billing_order stays correct.
        let members: Vec<PersonMember<'_>> = cast
            .iter()
            .map(|c| {
                (
                    c.name.as_str(),
                    c.provider_id.as_deref(),
                    c.image_url.as_deref(),
                    &c.remote_ids[..],
                )
            })
            .collect();
        let person_ids = self.reconcile_people(provider, &members).await?;

        // Tag the item in a single multi-row statement, preserving billing order.
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_cast \
                 (id, media_item_id, person_id, character_name, billing_order, created_at) ",
        );
        qb.push_values(
            cast.iter().zip(&person_ids),
            |mut b, (member, person_id)| {
                b.push_bind(MediaItemCastId::new())
                    .push_bind(item_id.clone())
                    .push_bind(person_id.clone())
                    .push_bind(member.character.clone())
                    .push_bind(member.order)
                    .push_bind(now);
            },
        );
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }

    /// Write a movie/episode's crew credits, reconciling each person to a
    /// `people` row **by provider id** (id-first, then new) and recording every
    /// observed person id in `provider_ids`. See [`Self::reconcile_people`].
    async fn write_crew(
        &mut self,
        item_id: ItemId,
        provider: &str,
        crew: &[ProviderCrewMember],
    ) -> Result<(), WriteError> {
        self.execute_generic_delete(
            TableName::MediaItemCrew,
            &["media_item_id"],
            &[SqlValue::text(item_id.as_str())],
        )
        .await?;

        if crew.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let members: Vec<PersonMember<'_>> = crew
            .iter()
            .map(|c| {
                (
                    c.name.as_str(),
                    c.provider_id.as_deref(),
                    c.image_url.as_deref(),
                    &c.remote_ids[..],
                )
            })
            .collect();
        let person_ids = self.reconcile_people(provider, &members).await?;

        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_crew \
                 (id, media_item_id, person_id, job, created_at) ",
        );
        qb.push_values(
            crew.iter().zip(&person_ids),
            |mut b, (member, person_id)| {
                b.push_bind(MediaItemCrewId::new())
                    .push_bind(item_id.clone())
                    .push_bind(person_id.clone())
                    .push_bind(member.job.clone())
                    .push_bind(now);
            },
        );
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }

    // ── Provider-id reconcile helpers (id-first, no name matching) ────────

    /// Reconcile a batch of people (distilled to [`PersonMember`]) to
    /// `people` row ids **by provider id**, then new. For each
    /// distinct person: ask the `provider_ids` registry (own provider id + any
    /// remote ids, e.g. the shared IMDb id) whether an existing `people` row
    /// already claims any of them; reuse that row — a human appearing under two
    /// spellings from two providers sharing an IMDb id collapses to one row.
    /// Only when no id matches do we insert a NEW person, and afterwards every
    /// observed id is seeded into the registry under the resolved row. Returns
    /// one `PersonId` per input element, in order.
    async fn reconcile_people(
        &mut self,
        provider: &str,
        members: &[PersonMember<'_>],
    ) -> Result<Vec<PersonId>, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // One batched registry lookup for the whole batch — instead of a
        // per-member OR-chain query — covering every candidate id across all
        // members, mapped back by (provider, key). Provider sources are
        // lowercased to match the insert-side normalization (H1).
        let mut all_candidates: Vec<(String, String)> = Vec::new();
        for (_, pid, _, remote_ids) in members {
            if let Some(p) = pid {
                all_candidates.push((provider.to_ascii_lowercase(), (*p).to_owned()));
            }
            for r in *remote_ids {
                all_candidates.push((r.source.to_ascii_lowercase(), r.id.clone()));
            }
        }
        let claimed = crate::models::provider_id::find_entity_ids_with_keys_on(
            &mut self.conn,
            crate::models::provider_id::ProviderIdEntity::Person,
            &all_candidates,
        )
        .await?;

        let mut person_ids: Vec<PersonId> = Vec::with_capacity(members.len());
        let mut id_by_key: std::collections::HashMap<String, PersonId> =
            std::collections::HashMap::new();
        let mut new_rows: Vec<(PersonId, String, Option<String>, Option<String>)> = Vec::new();

        for (i, (name, pid, image, remote_ids)) in members.iter().enumerate() {
            let key: String = match pid {
                Some(p) => (*p).to_owned(),
                // Unkeyed member: the batch-relative index keeps the lookup key
                // unique within THIS batch, but it is not stable across runs —
                // two same-name cast members with no id each get their own row.
                None => format!("anon-{i}"),
            };
            let resolved = if let Some(existing) = id_by_key.get(&key) {
                existing.clone()
            } else {
                let mut candidates: Vec<(String, String)> = Vec::new();
                if let Some(p) = pid {
                    candidates.push((provider.to_ascii_lowercase(), (*p).to_owned()));
                }
                for r in *remote_ids {
                    candidates.push((r.source.to_ascii_lowercase(), r.id.clone()));
                }
                // Reuse the first row that already claims any of the candidate
                // ids (deterministic — the batched lookup is ORDER BY entity_id).
                let existing_id = candidates
                    .iter()
                    .find_map(|(p, k)| claimed.get(&(p.clone(), k.clone())).cloned());
                let resolved = match existing_id {
                    Some(id) => PersonId::parse_str(&id)?,
                    None => {
                        let new = PersonId::new();
                        new_rows.push((
                            new.clone(),
                            (*name).to_owned(),
                            pid.map(str::to_owned),
                            image.map(str::to_owned),
                        ));
                        new
                    }
                };
                self.insert_entity_provider_ids(
                    "person",
                    resolved.as_str(),
                    provider,
                    *pid,
                    remote_ids,
                )
                .await?;
                id_by_key.insert(key, resolved.clone());
                resolved
            };
            person_ids.push(resolved);
        }

        if !new_rows.is_empty() {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO people \
                     (id, name, provider_id, headshot_url, created_at, updated_at) ",
            );
            qb.push_values(
                new_rows.iter(),
                |mut b, (id, name, provider_id, headshot_url)| {
                    b.push_bind(id.clone())
                        .push_bind(name.clone())
                        .push_bind(provider_id.clone())
                        .push_bind(headshot_url.clone())
                        .push_bind(now)
                        .push_bind(now);
                },
            );
            qb.build().execute(&mut self.conn).await?;
        }

        // Headshot rows + the people fast-path column (ADR-068 people art):
        // every member that carries an image URL gets a `people_images` row —
        // the cache index for the people headshot route — and
        // `people.headshot_url` is refreshed, including REUSED people, whose
        // rows the new-person insert above never touches (a person can gain
        // a headshot on a later enrichment from another provider). Prune the
        // stale rows, then one insert + one refresh statement, skipped when
        // no member has an image.
        let headshots: Vec<(PersonId, &str)> = members
            .iter()
            .zip(&person_ids)
            .filter_map(|((_, _, image, _), person_id)| {
                image.as_deref().map(|url| (person_id.clone(), url))
            })
            .collect();
        if !headshots.is_empty() {
            // Replace-per-person semantics for the single headshot kind: prune
            // rows whose URL is NOT in this harvest BEFORE the upsert below, so
            // `find_best_person_kind` can never keep serving an outdated photo
            // while `people.headshot_url` points at the new one — the cache
            // route and the DTO fast-path must agree. Rows whose URL is
            // unchanged survive, preserving their row id + cached bytes (and
            // pre-existing duplicates from older runs self-heal). One statement
            // via a VALUES CTE + EXISTS (no UPDATE ... FROM, so it runs on
            // SQLite < 3.33 too).
            let mut prune = sqlx::QueryBuilder::<sqlx::Sqlite>::new("WITH nh(person_id, url) AS (");
            prune.push_values(headshots.iter(), |mut b, (person_id, url)| {
                b.push_bind(person_id.as_str()).push_bind(*url);
            });
            prune.push(
                ") DELETE FROM people_images \
                 WHERE kind = 'headshot' AND EXISTS ( \
                     SELECT 1 FROM nh \
                     WHERE nh.person_id = people_images.person_id \
                       AND nh.url != people_images.url)",
            );
            prune.build().execute(&mut self.conn).await?;

            let images: Vec<ProviderImage> = headshots
                .iter()
                .map(|(_, url)| ProviderImage::new(*url, "headshot"))
                .collect();
            let rows: Vec<(String, &ProviderImage)> = headshots
                .iter()
                .zip(&images)
                .map(|((person_id, _), img)| (person_id.to_string(), img))
                .collect();
            self.insert_images_per_owner(TableName::PeopleImages, "person_id", provider, &rows)
                .await?;
            self.refresh_person_headshot_urls(&headshots).await?;
        }

        Ok(person_ids)
    }

    /// Refresh `people.headshot_url` (the DTO's read fast-path) for the
    /// headshotted persons above. One statement via a VALUES CTE; the
    /// `updated_at` guard skips rows whose value is unchanged, so
    /// re-enrichment never churns `updated_at` on no-op runs. Uses a scalar
    /// subquery instead of `UPDATE ... FROM`, so it runs on system-linked
    /// SQLite < 3.33 too.
    async fn refresh_person_headshot_urls(
        &mut self,
        headshots: &[(PersonId, &str)],
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        // `push_values` emits the `VALUES` keyword + rows, so the prefix ends
        // at the CTE's open paren. `push_bind` appends its own `?`, so the
        // `updated_at` placeholder comes from the bind, not the raw SQL.
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new("WITH nh(id, url) AS (");
        qb.push_values(headshots.iter(), |mut b, (person_id, url)| {
            b.push_bind(person_id.as_str()).push_bind(*url);
        });
        qb.push(
            ") UPDATE people \
             SET headshot_url = (SELECT url FROM nh WHERE nh.id = people.id), \
                 updated_at = CASE \
                     WHEN headshot_url IS (SELECT url FROM nh WHERE nh.id = people.id) \
                     THEN updated_at ELSE ",
        );
        qb.push_bind(now);
        qb.push(
            " END \
             WHERE EXISTS (SELECT 1 FROM nh WHERE nh.id = people.id)",
        );
        qb.build().execute(&mut self.conn).await?;
        Ok(())
    }

    /// Reconcile a batch of genres to `genres` rows by provider id (see
    /// [`Self::reconcile_people`]), falling back to the DB-enforced unique genre
    /// **name** only when the id doesn't match. Unlike people/movies — where two
    /// entities can legitimately share a name — the `genres.name` column is
    /// UNIQUE, so reusing by name is safe and correct there. The fallback
    /// matches by **normalized** name ([`normalize_genre_name`]): TMDb and TVDb
    /// spell the same genre differently, so exact-name reuse alone would create
    /// duplicate genre rows across providers.
    async fn reconcile_genres(
        &mut self,
        provider: &str,
        genres: &[GenreMember<'_>],
    ) -> Result<Vec<GenreId>, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // One batched registry lookup for the whole batch (see
        // [`Self::reconcile_people`]).
        let mut all_candidates: Vec<(String, String)> = Vec::new();
        for (_, gid, remote_ids) in genres {
            if let Some(g) = gid {
                all_candidates.push((provider.to_ascii_lowercase(), (*g).to_owned()));
            }
            for r in *remote_ids {
                all_candidates.push((r.source.to_ascii_lowercase(), r.id.clone()));
            }
        }
        let claimed = crate::models::provider_id::find_entity_ids_with_keys_on(
            &mut self.conn,
            crate::models::provider_id::ProviderIdEntity::Genre,
            &all_candidates,
        )
        .await?;

        let mut genre_ids: Vec<GenreId> = Vec::with_capacity(genres.len());
        let mut id_by_key: std::collections::HashMap<String, GenreId> =
            std::collections::HashMap::new();
        // Genres resolved so far in this batch, keyed by normalized name — the
        // cross-provider dedup path (see the doc comment).
        let mut id_by_norm: std::collections::HashMap<String, GenreId> =
            std::collections::HashMap::new();
        // Lazily loaded (id, name) of every existing genre: the table is small
        // (hundreds of rows), so one full read per batch beats N exact-name
        // queries and lets the normalized match run in Rust.
        let mut db_norm: Option<std::collections::HashMap<String, GenreId>> = None;
        let mut new_rows: Vec<(GenreId, String)> = Vec::new();

        for (name, gid, remote_ids) in genres {
            let key: String = match gid {
                Some(g) => (*g).to_owned(),
                None => (*name).to_owned(),
            };
            let resolved = if let Some(existing) = id_by_key.get(&key) {
                existing.clone()
            } else {
                let mut candidates: Vec<(String, String)> = Vec::new();
                if let Some(g) = gid {
                    candidates.push((provider.to_ascii_lowercase(), (*g).to_owned()));
                }
                for r in *remote_ids {
                    candidates.push((r.source.to_ascii_lowercase(), r.id.clone()));
                }
                let existing_id = candidates
                    .iter()
                    .find_map(|(p, k)| claimed.get(&(p.clone(), k.clone())).cloned());
                let resolved = match existing_id {
                    Some(id) => GenreId::parse_str(&id)?,
                    None => {
                        // Id-first missed: reuse by normalized name (the column
                        // is UNIQUE, so this is unambiguous) — either one seen
                        // earlier in this batch or already in the DB. TMDb and
                        // TVDb spell the same genre differently ("Science
                        // Fiction" vs "Science-Fiction"), so exact-name reuse
                        // alone would duplicate genres across providers.
                        let norm = normalize_genre_name(name);
                        let by_norm = match id_by_norm.get(&norm) {
                            Some(g) => Some(g.clone()),
                            None => {
                                if db_norm.is_none() {
                                    let mut map = std::collections::HashMap::new();
                                    for (id, n) in sqlx::query_as::<_, (String, String)>(
                                        "SELECT id, name FROM genres",
                                    )
                                    .fetch_all(&mut self.conn)
                                    .await?
                                    {
                                        map.insert(
                                            normalize_genre_name(&n),
                                            GenreId::parse_str(&id)?,
                                        );
                                    }
                                    db_norm = Some(map);
                                }
                                db_norm.as_ref().unwrap().get(&norm).cloned()
                            }
                        };
                        match by_norm {
                            Some(genre_id) => {
                                id_by_norm.insert(norm.clone(), genre_id.clone());
                                genre_id
                            }
                            None => {
                                let new = GenreId::new();
                                id_by_norm.insert(norm.clone(), new.clone());
                                new_rows.push((new.clone(), (*name).to_owned()));
                                new
                            }
                        }
                    }
                };
                self.insert_entity_provider_ids(
                    "genre",
                    resolved.as_str(),
                    provider,
                    *gid,
                    remote_ids,
                )
                .await?;
                id_by_key.insert(key, resolved.clone());
                resolved
            };
            genre_ids.push(resolved);
        }

        if !new_rows.is_empty() {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO genres (id, name, created_at, updated_at) ",
            );
            qb.push_values(new_rows.iter(), |mut b, (id, name)| {
                b.push_bind(id.clone())
                    .push_bind(name.clone())
                    .push_bind(now)
                    .push_bind(now);
            });
            qb.build().execute(&mut self.conn).await?;
        }

        Ok(genre_ids)
    }

    /// Reconcile a batch of companies to `companies` rows by provider id
    /// (id-first, then new), seeding `provider_ids`. Returns one `CompanyId` per
    /// input element in order.
    async fn reconcile_companies(
        &mut self,
        provider: &str,
        companies: &[CompanyMember<'_>],
    ) -> Result<Vec<CompanyId>, WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // One batched registry lookup for the whole batch (see
        // [`Self::reconcile_people`]). Companies have no cross-provider id, so
        // the only candidate is the provider's own company id; a provider that
        // omits it gets a fresh row per run (deliberate — `companies.name` is
        // NOT unique, so name reuse could merge two different companies).
        let mut all_candidates: Vec<(String, String)> = Vec::new();
        for (_, cid, _) in companies {
            if let Some(c) = cid {
                all_candidates.push((provider.to_ascii_lowercase(), (*c).to_owned()));
            }
        }
        let claimed = crate::models::provider_id::find_entity_ids_with_keys_on(
            &mut self.conn,
            crate::models::provider_id::ProviderIdEntity::Company,
            &all_candidates,
        )
        .await?;

        let mut company_ids: Vec<CompanyId> = Vec::with_capacity(companies.len());
        let mut id_by_key: std::collections::HashMap<String, CompanyId> =
            std::collections::HashMap::new();
        let mut new_rows: Vec<(CompanyId, String, Option<String>, Option<String>)> = Vec::new();

        for (name, cid, slug) in companies {
            let key: String = match cid {
                Some(c) => (*c).to_owned(),
                None => (*name).to_owned(),
            };
            let resolved = if let Some(existing) = id_by_key.get(&key) {
                existing.clone()
            } else {
                let candidates: Vec<(String, String)> = match cid {
                    Some(c) => vec![(provider.to_ascii_lowercase(), (*c).to_owned())],
                    None => vec![],
                };
                let existing_id = candidates
                    .iter()
                    .find_map(|(p, k)| claimed.get(&(p.clone(), k.clone())).cloned());
                let resolved = match existing_id {
                    Some(id) => CompanyId::parse_str(&id)?,
                    None => {
                        let new = CompanyId::new();
                        new_rows.push((
                            new.clone(),
                            (*name).to_owned(),
                            cid.map(|c| (*c).to_owned()),
                            slug.map(|s| (*s).to_owned()),
                        ));
                        new
                    }
                };
                let company_key: Option<&str> = match cid {
                    Some(c) => Some(*c),
                    None => None,
                };
                self.insert_entity_provider_ids(
                    "company",
                    resolved.as_str(),
                    provider,
                    company_key,
                    &[],
                )
                .await?;
                id_by_key.insert(key, resolved.clone());
                resolved
            };
            company_ids.push(resolved);
        }

        if !new_rows.is_empty() {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO companies \
                     (id, name, provider_id, slug, created_at, updated_at) ",
            );
            qb.push_values(new_rows.iter(), |mut b, (id, name, cid, slug)| {
                b.push_bind(id.clone())
                    .push_bind(name.clone())
                    .push_bind(cid.clone())
                    .push_bind(slug.clone())
                    .push_bind(now)
                    .push_bind(now);
            });
            qb.build().execute(&mut self.conn).await?;
        }

        Ok(company_ids)
    }

    /// Write a movie/episode's production companies, reconciling each to a
    /// `companies` row by provider id and recording the provider id in
    /// `provider_ids`. Seed first-class company storage instead of dropping it.
    async fn write_companies(
        &mut self,
        item_id: ItemId,
        provider: &str,
        companies: &[ProviderCompany],
    ) -> Result<(), WriteError> {
        self.execute_generic_delete(
            TableName::MediaItemCompanies,
            &["media_item_id"],
            &[SqlValue::text(item_id.as_str())],
        )
        .await?;

        if companies.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let members: Vec<CompanyMember<'_>> = companies
            .iter()
            .map(|c| (c.name.as_str(), c.provider_id.as_deref(), c.slug.as_deref()))
            .collect();
        let company_ids = self.reconcile_companies(provider, &members).await?;

        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_companies \
                 (id, media_item_id, company_id, created_at) ",
        );
        qb.push_values(company_ids.iter(), |mut b, company_id| {
            b.push_bind(MediaItemCompanyId::new())
                .push_bind(item_id.clone())
                .push_bind(company_id.clone())
                .push_bind(now);
        });
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }

    // ── Reply helpers ──────────────────────────────────────────────────────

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
            | WriteCommand::DeleteAllSessionsExcept { reply, .. }
            | WriteCommand::DeleteUserSessionsExcept { reply, .. }
            | WriteCommand::DeleteLibrary { reply, .. }
            | WriteCommand::DeleteItem { reply, .. }
            | WriteCommand::CreateUserWithProfile { reply, .. }
            | WriteCommand::UpdateUserWithProfile { reply, .. }
            | WriteCommand::GenericInsert { reply, .. }
            | WriteCommand::GenericUpdate { reply, .. }
            | WriteCommand::GenericDelete { reply, .. }
            | WriteCommand::GenericUpsert { reply, .. }
            | WriteCommand::ReplaceMarkers { reply, .. }
            | WriteCommand::ClearManualMarkers { reply, .. }
            | WriteCommand::UpsertMarkerAnalysis { reply, .. } => ReplyChannel::Rows(reply),
            #[cfg(any(test, feature = "test-utils"))]
            WriteCommand::TestPanic { reply, .. } => ReplyChannel::Rows(reply),
        }
    }
}

// ── Helper ─────────────────────────────────────────────────────────────────

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use mariner_types::providers::{ProviderMediaType, ProviderSeason};

    #[tokio::test]
    async fn actor_single_command_succeeds() {
        let (mut actor, handle) = new_test_actor().await;
        tokio::spawn(async move { actor.run().await });

        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        let (tx, rx) = oneshot::channel();
        handle
            .send_low(WriteCommand::ClearMissingBatch {
                item_ids: Vec::new(),
                reply: tx,
            })
            .unwrap();

        let result = rx.await.unwrap();
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn actor_batch_drains_both_channels() {
        let (mut actor, handle) = new_test_actor().await;
        tokio::spawn(async move { actor.run().await });

        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        let (tx1, rx1) = oneshot::channel();
        let (tx2, rx2) = oneshot::channel();

        handle
            .send_low(WriteCommand::ClearMissingBatch {
                item_ids: Vec::new(),
                reply: tx1,
            })
            .unwrap();
        handle
            .send_high(WriteCommand::ClearMissingBatch {
                item_ids: Vec::new(),
                reply: tx2,
            })
            .unwrap();

        assert!(rx1.await.unwrap().is_ok());
        assert!(rx2.await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn actor_handle_drop_does_not_panic() {
        let (_actor, handle) = new_test_actor().await;

        let (tx, _rx) = oneshot::channel();
        handle
            .send_low(WriteCommand::ClearMissingBatch {
                item_ids: Vec::new(),
                reply: tx,
            })
            .unwrap();
        // Drop all handles — the actor isn't spawned so no processing, but
        // the channel persists until both ends are dropped. The test just
        // verifies no panics during construction and send.
    }

    /// D3: with per-command savepoints, a failure in one command does NOT
    /// affect unrelated commands in the same batch.
    #[tokio::test]
    async fn batch_savepoint_isolates_failures() {
        let (mut actor, handle) = new_test_actor().await;

        // Send both commands before spawning so they land in the same batch.
        // First command: valid insert.
        let (tx1, rx1) = oneshot::channel();
        handle
            .send_low(WriteCommand::GenericInsert {
                table: TableName::MediaItems,
                columns: vec![
                    "id",
                    "library_id",
                    "path",
                    "size",
                    "mtime",
                    "created_at",
                    "updated_at",
                ],
                values: vec![
                    SqlValue::text("valid-row"),
                    SqlValue::text("lib-1"),
                    SqlValue::text("/tmp/valid.mkv"),
                    SqlValue::integer(100),
                    SqlValue::integer(1000),
                    SqlValue::integer(1),
                    SqlValue::integer(1),
                ],
                reply: tx1,
            })
            .unwrap();

        // Second command: same id → UNIQUE constraint violation.
        let (tx2, rx2) = oneshot::channel();
        handle
            .send_low(WriteCommand::GenericInsert {
                table: TableName::MediaItems,
                columns: vec![
                    "id",
                    "library_id",
                    "path",
                    "size",
                    "mtime",
                    "created_at",
                    "updated_at",
                ],
                values: vec![
                    SqlValue::text("valid-row"),
                    SqlValue::text("lib-1"),
                    SqlValue::text("/tmp/dupe.mkv"),
                    SqlValue::integer(200),
                    SqlValue::integer(2000),
                    SqlValue::integer(2),
                    SqlValue::integer(2),
                ],
                reply: tx2,
            })
            .unwrap();

        tokio::spawn(async move { actor.run().await });

        let r1 = rx1.await.unwrap();
        let r2 = rx2.await.unwrap();

        assert!(r1.is_ok(), "first (valid) insert must succeed");
        assert!(r2.is_err(), "second (duplicate) insert must fail");

        assert!(
            format!("{r2:?}").contains("UNIQUE"),
            "error should mention UNIQUE constraint, got: {r2:?}"
        );
    }

    /// The account and its profile are written inside one per-command
    /// savepoint, so a profile failure must undo the account insert. This
    /// pins the "no account without a profile" invariant against a future
    /// refactor that splits the two INSERTs out of the savepoint.
    #[tokio::test]
    async fn create_user_with_profile_is_atomic() {
        let db = test_support::test_db().await;
        let existing = test_support::seed_user(&db.handle, "existing", false).await;
        let existing_profile =
            crate::models::profile::find_by_user_id(&db.pool, existing.id.clone())
                .await
                .expect("seeded account has a profile");

        let now = test_support::now_secs();
        let (tx, rx) = oneshot::channel();
        db.handle
            .send_high(WriteCommand::CreateUserWithProfile {
                user: NewUser {
                    username: "ghost".to_owned(),
                    password_hash: "hash".to_owned(),
                    display_name: Some("Ghost".to_owned()),
                    is_admin: false,
                    created_at: now,
                    updated_at: now,
                },
                // Reusing the existing profile id forces the profile INSERT to
                // fail after the account INSERT has already run.
                profile: NewProfile {
                    user_id: crate::UserId::new(),
                    display_name: "Ghost".to_owned(),
                    kind: mariner_types::ProfileKind::Standard,
                    avatar_key: None,
                    max_content_rating: None,
                    created_at: now,
                    updated_at: now,
                },
                profile_id: existing_profile.id.clone(),
                reply: tx,
            })
            .expect("actor running");

        let result = rx.await.expect("reply");
        assert!(
            result.is_err(),
            "conflicting profile id must fail the command"
        );

        let accounts: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = 'ghost'")
                .fetch_one(&db.pool)
                .await
                .expect("count accounts");
        assert_eq!(
            accounts, 0,
            "the account insert must roll back with the failed profile insert"
        );
    }

    /// D1: high-priority command executes before low-priority in the same
    /// tick. Uses a shared unique key: both commands insert the same id —
    /// whichever executes first succeeds, the second hits a UNIQUE conflict.
    /// Since drain fills high_prio before low_prio, the high-prio command
    /// must be first in the batch and therefore succeed.
    #[tokio::test]
    async fn priority_ordering_high_executes_before_low() {
        let (mut actor, handle) = new_test_actor().await;

        // Send low-prio first (it sits in the channel).
        let (tx_low, rx_low) = oneshot::channel();
        handle
            .send_low(WriteCommand::GenericInsert {
                table: TableName::MediaItems,
                columns: vec![
                    "id",
                    "library_id",
                    "path",
                    "size",
                    "mtime",
                    "created_at",
                    "updated_at",
                ],
                values: vec![
                    SqlValue::text("order-test"),
                    SqlValue::text("lib-1"),
                    SqlValue::text("/tmp/low.mkv"),
                    SqlValue::integer(100),
                    SqlValue::integer(1000),
                    SqlValue::integer(1),
                    SqlValue::integer(1),
                ],
                reply: tx_low,
            })
            .unwrap();

        // Then send high-prio with the SAME id.
        // drain() pulls high_prio first → high-prio is earlier in batch.
        let (tx_high, rx_high) = oneshot::channel();
        handle
            .send_high(WriteCommand::GenericInsert {
                table: TableName::MediaItems,
                columns: vec![
                    "id",
                    "library_id",
                    "path",
                    "size",
                    "mtime",
                    "created_at",
                    "updated_at",
                ],
                values: vec![
                    SqlValue::text("order-test"),
                    SqlValue::text("lib-1"),
                    SqlValue::text("/tmp/high.mkv"),
                    SqlValue::integer(200),
                    SqlValue::integer(2000),
                    SqlValue::integer(2),
                    SqlValue::integer(2),
                ],
                reply: tx_high,
            })
            .unwrap();

        tokio::spawn(async move { actor.run().await });

        let r_high = rx_high.await.unwrap();
        let r_low = rx_low.await.unwrap();

        assert!(
            r_high.is_ok(),
            "high-prio (first in batch) must succeed, got: {r_high:?}"
        );
        assert!(
            r_low.is_err(),
            "low-prio (second in batch) must hit UNIQUE conflict, got: {r_low:?}"
        );
    }

    /// D5: a panic in one command handler does NOT kill the actor —
    /// subsequent batches still process successfully.
    #[tokio::test]
    async fn actor_panic_recovery_continues_processing() {
        let (mut actor, handle) = new_test_actor().await;
        tokio::spawn(async move { actor.run().await });
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        let (tx_panic, rx_panic) = oneshot::channel();
        handle
            .send_low(WriteCommand::TestPanic { reply: tx_panic })
            .unwrap();

        let r = rx_panic.await.unwrap();
        assert!(
            matches!(r, Err(WriteError::ActorPanicked)),
            "panic must yield ActorPanicked, got: {r:?}"
        );

        // The actor must still be alive — send a normal command.
        let (tx_ok, rx_ok) = oneshot::channel();
        handle
            .send_low(WriteCommand::ClearMissingBatch {
                item_ids: Vec::new(),
                reply: tx_ok,
            })
            .unwrap();

        let r2 = rx_ok.await.unwrap();
        assert!(r2.is_ok(), "actor must still process commands after panic");
    }

    /// D5: a panic in one command does NOT affect other commands in the
    /// same batch. cmd1 succeeds, cmd2 panics → cmd1's work is committed,
    /// cmd2's caller gets ActorPanicked.
    #[tokio::test]
    async fn panic_isolation_in_batch_does_not_affect_sibling_commands() {
        let (mut actor, handle) = new_test_actor().await;

        // Queue both commands before spawning → same batch.
        let (tx_ok, rx_ok) = oneshot::channel();
        handle
            .send_low(WriteCommand::GenericInsert {
                table: TableName::MediaItems,
                columns: vec![
                    "id",
                    "library_id",
                    "path",
                    "size",
                    "mtime",
                    "created_at",
                    "updated_at",
                ],
                values: vec![
                    SqlValue::text("panic-isolation-ok"),
                    SqlValue::text("lib-1"),
                    SqlValue::text("/tmp/ok.mkv"),
                    SqlValue::integer(100),
                    SqlValue::integer(1000),
                    SqlValue::integer(1),
                    SqlValue::integer(1),
                ],
                reply: tx_ok,
            })
            .unwrap();

        let (tx_panic, rx_panic) = oneshot::channel();
        handle
            .send_low(WriteCommand::TestPanic { reply: tx_panic })
            .unwrap();

        tokio::spawn(async move { actor.run().await });

        let r_ok = rx_ok.await.unwrap();
        let r_panic = rx_panic.await.unwrap();

        assert!(
            r_ok.is_ok(),
            "cmd1 (valid insert) must succeed despite sibling panic, got: {r_ok:?}"
        );
        assert!(
            matches!(r_panic, Err(WriteError::ActorPanicked)),
            "cmd2 (TestPanic) must yield ActorPanicked, got: {r_panic:?}"
        );
    }

    /// D4-adjacent: GenericInsert produces a correct row in the database.
    #[tokio::test]
    async fn generic_insert_writes_correct_row() {
        let (mut actor, handle) = new_test_actor().await;
        tokio::spawn(async move { actor.run().await });
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        let item_id = ItemId::new();
        let lib_id = LibraryId::new();

        let (tx, rx) = oneshot::channel();
        handle
            .send_low(WriteCommand::GenericInsert {
                table: TableName::MediaItems,
                columns: vec![
                    "id",
                    "library_id",
                    "path",
                    "size",
                    "mtime",
                    "created_at",
                    "updated_at",
                ],
                values: vec![
                    SqlValue::text(item_id.to_string()),
                    SqlValue::text(lib_id.to_string()),
                    SqlValue::text("/tmp/movie.mkv"),
                    SqlValue::integer(1024),
                    SqlValue::integer(9999),
                    SqlValue::integer(1),
                    SqlValue::integer(1),
                ],
                reply: tx,
            })
            .unwrap();

        let result = rx.await.unwrap();
        assert!(result.is_ok(), "GenericInsert should succeed");
        assert_eq!(result.unwrap(), 1, "should affect 1 row");
    }

    /// D4-adjacent: GenericDelete removes a row.
    #[tokio::test]
    async fn generic_delete_removes_row() {
        let (mut actor, handle) = new_test_actor().await;

        // Insert a row first (outside the batch, directly on the connection).
        let item_id = "del-test";
        let lib_id = "lib-del";
        sqlx::query(
            "INSERT INTO media_items (id, library_id, path, size, mtime, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(item_id)
        .bind(lib_id)
        .bind("/tmp/del.mkv")
        .bind(100i64)
        .bind(1000i64)
        .bind(1i64)
        .bind(1i64)
        .execute(&mut actor.conn)
        .await
        .expect("insert row for delete test");

        tokio::spawn(async move { actor.run().await });
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        let (tx, rx) = oneshot::channel();
        handle
            .send_low(WriteCommand::GenericDelete {
                table: TableName::MediaItems,
                filter_columns: vec!["id"],
                filter_values: vec![SqlValue::text(item_id)],
                reply: tx,
            })
            .unwrap();

        let result = rx.await.unwrap();
        assert!(result.is_ok(), "GenericDelete should succeed");
        assert_eq!(result.unwrap(), 1, "should delete 1 row");
    }

    /// MAR-024/ADR-067 genre dedup: two providers spelling the same genre
    /// differently ("Science Fiction" vs "Science-Fiction") reconcile to ONE
    /// `genres` row via the normalized-name fallback, and both provider ids
    /// are recorded on it — so later id-first lookups chain to the same row.
    #[tokio::test]
    async fn write_genres_dedups_cross_provider_spellings() {
        let (mut actor, _handle) = new_test_actor().await;

        let item_id = ItemId::new();
        sqlx::query(
            "INSERT INTO media_items (id, library_id, path, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(item_id.as_str())
        .bind("lib-tv")
        .bind("/tv/show/s01e01.mkv")
        .bind(1i64)
        .bind(1i64)
        .execute(&mut actor.conn)
        .await
        .expect("insert media item for genre test");

        let genre = |name: &str, provider_id: &str| {
            vec![ProviderGenre {
                provider_id: Some(provider_id.to_owned()),
                name: name.to_owned(),
                remote_ids: vec![],
            }]
        };

        actor
            .write_genres(item_id.clone(), "tmdb", &genre("Science Fiction", "878"))
            .await
            .expect("write tmdb genres");
        actor
            .write_genres(item_id.clone(), "tvdb", &genre("Science-Fiction", "120"))
            .await
            .expect("write tvdb genres");

        let count: i64 = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM genres")
            .fetch_one(&mut actor.conn)
            .await
            .expect("count genres");
        assert_eq!(count, 1, "cross-provider spellings must dedup to one row");

        let name: String = sqlx::query_scalar::<_, String>("SELECT name FROM genres LIMIT 1")
            .fetch_one(&mut actor.conn)
            .await
            .expect("genre name");
        assert_eq!(name, "Science Fiction", "first-seen display name wins");

        let keys: i64 = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM provider_ids \
             WHERE entity_type = 'genre' AND entity_id = (SELECT id FROM genres LIMIT 1)",
        )
        .fetch_one(&mut actor.conn)
        .await
        .expect("count provider ids");
        assert_eq!(keys, 2, "both provider ids recorded on the single row");
    }

    async fn new_test_actor() -> (WriteActor, WriteActorHandle) {
        let conn = SqliteConnectOptions::new()
            .filename(":memory:")
            .create_if_missing(true)
            .pragma("journal_mode", "WAL")
            .pragma("synchronous", "NORMAL")
            .connect()
            .await
            .expect("in-memory actor connection");

        let (mut actor, handle) = {
            let (high_tx, high_rx) = mpsc::unbounded_channel();
            let (low_tx, low_rx) = mpsc::unbounded_channel();

            let h = WriteActorHandle {
                high_prio: high_tx,
                low_prio: low_tx,
            };

            let a = WriteActor {
                high_prio: high_rx,
                low_prio: low_rx,
                conn,
            };

            (a, h)
        };

        // Create minimal schema for tests.
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS media_items (
                id TEXT PRIMARY KEY,
                library_id TEXT NOT NULL,
                path TEXT NOT NULL,
                size INTEGER,
                mtime INTEGER,
                missing INTEGER DEFAULT 0,
                file_size INTEGER,
                file_mtime INTEGER,
                missing_since INTEGER,
                season_id TEXT,
                episode_number INTEGER,
                album_id TEXT,
                track_number INTEGER,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            )",
        )
        .execute(&mut actor.conn)
        .await
        .expect("create media_items table");

        // A second table for priority/atomicity tests.
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS test_counter (
                id TEXT PRIMARY KEY,
                value INTEGER NOT NULL
            )",
        )
        .execute(&mut actor.conn)
        .await
        .expect("create test_counter table");

        // Tables the genre/company reconcile paths write through (mirrors the
        // real migrations): `genres` + its tag join, and the polymorphic
        // `provider_ids` registry (UNIQUE triplet drives the ON CONFLICT
        // upsert in insert_entity_provider_ids).
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS genres (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            )",
        )
        .execute(&mut actor.conn)
        .await
        .expect("create genres table");
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS media_item_genres (
                id TEXT PRIMARY KEY,
                media_item_id TEXT NOT NULL,
                genre_id TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                UNIQUE(media_item_id, genre_id)
            )",
        )
        .execute(&mut actor.conn)
        .await
        .expect("create media_item_genres table");
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS provider_ids (
                id TEXT PRIMARY KEY,
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                provider_key TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                UNIQUE(entity_type, provider, provider_key)
            )",
        )
        .execute(&mut actor.conn)
        .await
        .expect("create provider_ids table");
        // Tables the people-reconcile path writes through (mirrors the real
        // migrations 20260731000002 + 20260827000002): `people` and its
        // headshot `people_images` cache rows.
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS people (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                provider_id TEXT,
                headshot_url TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            )",
        )
        .execute(&mut actor.conn)
        .await
        .expect("create people table");
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS people_images (
                id TEXT PRIMARY KEY,
                person_id TEXT NOT NULL REFERENCES people(id) ON DELETE RESTRICT,
                kind TEXT NOT NULL,
                provider TEXT NOT NULL,
                url TEXT NOT NULL,
                width INTEGER,
                height INTEGER,
                language TEXT,
                score REAL,
                sort INTEGER,
                content_type TEXT,
                cached_at INTEGER,
                cached_size INTEGER,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                UNIQUE(person_id, kind, url)
            )",
        )
        .execute(&mut actor.conn)
        .await
        .expect("create people_images table");

        (actor, handle)
    }

    /// Headshot rows are replace-per-person: a changed URL must supersede the
    /// old `people_images` row (not accumulate beside it, where
    /// `find_best_person_kind` keeps serving the stale photo), while an
    /// unchanged URL keeps its row id + cached bytes. `people.headshot_url`
    /// (the DTO fast-path) and the headshot route must agree at every step.
    #[tokio::test]
    async fn reconcile_people_headshots_replace_stale_urls() {
        let (mut actor, _handle) = new_test_actor().await;

        let members = |url: Option<&'static str>| -> Vec<PersonMember<'static>> {
            vec![("Keanu Reeves", Some("tmdb-6384"), url, &[])]
        };

        // Harvest 1: person created WITH a headshot.
        let ids = actor
            .reconcile_people("tmdb", &members(Some("https://img.example/a.jpg")))
            .await
            .unwrap();
        let person_id = ids[0].to_string();
        let (count, url, fast_path) = sqlx::query_as::<_, (i64, String, String)>(
            "SELECT COUNT(*), pi.url, p.headshot_url \
                 FROM people_images pi JOIN people p ON p.id = pi.person_id \
                 WHERE pi.person_id = ?1 AND pi.kind = 'headshot'",
        )
        .bind(&person_id)
        .fetch_one(&mut actor.conn)
        .await
        .unwrap();
        assert_eq!(
            (count, url.as_str(), fast_path.as_str()),
            (1, "https://img.example/a.jpg", "https://img.example/a.jpg")
        );
        let first_row_id: String = sqlx::query_scalar(
            "SELECT id FROM people_images WHERE person_id = ?1 AND kind = 'headshot'",
        )
        .bind(&person_id)
        .fetch_one(&mut actor.conn)
        .await
        .unwrap();

        // Harvest 2: same person, NEW headshot URL — the old row is pruned.
        actor
            .reconcile_people("tmdb", &members(Some("https://img.example/b.jpg")))
            .await
            .unwrap();
        let (count, url, fast_path) = sqlx::query_as::<_, (i64, String, String)>(
            "SELECT COUNT(*), pi.url, p.headshot_url \
                 FROM people_images pi JOIN people p ON p.id = pi.person_id \
                 WHERE pi.person_id = ?1 AND pi.kind = 'headshot'",
        )
        .bind(&person_id)
        .fetch_one(&mut actor.conn)
        .await
        .unwrap();
        assert_eq!(
            (count, url.as_str(), fast_path.as_str()),
            (1, "https://img.example/b.jpg", "https://img.example/b.jpg")
        );
        let second_row_id: String = sqlx::query_scalar(
            "SELECT id FROM people_images WHERE person_id = ?1 AND kind = 'headshot'",
        )
        .bind(&person_id)
        .fetch_one(&mut actor.conn)
        .await
        .unwrap();
        assert_ne!(
            second_row_id, first_row_id,
            "changed URL gets a fresh row after the stale one is pruned"
        );

        // Harvest 3: unchanged URL — same row id survives (cache preserved).
        actor
            .reconcile_people("tmdb", &members(Some("https://img.example/b.jpg")))
            .await
            .unwrap();
        let (count, row_id) = sqlx::query_as::<_, (i64, String)>(
            "SELECT COUNT(*), id FROM people_images \
             WHERE person_id = ?1 AND kind = 'headshot'",
        )
        .bind(&person_id)
        .fetch_one(&mut actor.conn)
        .await
        .unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            row_id, second_row_id,
            "unchanged URL must not churn the row id"
        );

        // Harvest 4: person loses the headshot — no rows are touched, but a
        // later re-appearance must not resurrect a stale URL either.
        actor
            .reconcile_people("tmdb", &members(None))
            .await
            .unwrap();
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM people_images \
             WHERE person_id = ?1 AND kind = 'headshot'",
        )
        .bind(&person_id)
        .fetch_one(&mut actor.conn)
        .await
        .unwrap();
        assert_eq!(count, 1, "no headshot in harvest keeps the last known row");
    }

    /// Insert an episode media-item linked to a season (mirrors the
    /// enrichment-service test helper). The season's row carries the season
    /// number; the item only needs a position within it.
    async fn insert_episode_item(
        handle: &WriteActorHandle,
        library_id: &LibraryId,
        season_id: &SeasonId,
        episode_number: i64,
        path: &str,
    ) -> ItemId {
        let t = test_support::now_secs();
        crate::models::media_item::insert(
            handle,
            &NewMediaItem::builder()
                .library_id(library_id.clone())
                .path(path.to_owned())
                .size(1024)
                .mtime(t)
                .season_id(Some(season_id.clone()))
                .episode_number(Some(episode_number))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert episode item")
        .id
    }

    /// D3-absolute fallback: a provider episode whose `(season_number,
    /// episode_number)` has no local file may still correspond to a real local
    /// file under the provider's own numbering (season offsets, specials
    /// folded into a numbered season, ...). TVDb's season-agnostic
    /// `absolute_number` maps onto the 1-based position of the sorted local
    /// episode sequence, so the metadata lands on the right local file instead
    /// of being skipped. Episodes with no local file at all still warn + skip
    /// (D3).
    #[tokio::test]
    async fn enrich_show_full_absolute_number_pairs_renumbered_provider_episode() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        let show = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Renumbered Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let s1 = test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season 1");

        // Local files live flat in season 1 (S1E1..S1E4 — complete, no gaps)
        // while the provider splits the same episodes across seasons 1+2.
        // Sorted local positions: S1E1=1, S1E2=2, S1E3=3, S1E4=4.
        let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/renum/s1e1.mkv").await;
        let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/renum/s1e2.mkv").await;
        let ep_1c = insert_episode_item(&handle, &lib.id, &s1.id, 3, "/renum/s1e3.mkv").await;
        let ep_1d = insert_episode_item(&handle, &lib.id, &s1.id, 4, "/renum/s1e4.mkv").await;

        // Provider S2E1/S2E2 have NO exact local match but ARE the 3rd/4th
        // local episodes (absolute 3/4). Provider S3E1 (absolute 5) has no
        // local file at all → must keep the D3 warn + skip.
        let metadata = ProviderMetadata {
            provider_id: "stub-tv-renum".into(),
            title: "Renumbered Show".into(),
            media_type: ProviderMediaType::Tv,
            provider: "stub".into(),
            seasons: vec![
                ProviderSeason {
                    season_number: 1,
                    episode_count: Some(2),
                    provider_id: Some("stub-season-1".into()),
                    episodes: vec![
                        ProviderEpisode {
                            season_number: 1,
                            episode_number: 1,
                            name: Some("Pilot".into()),
                            provider_id: Some("stub-ep-101".into()),
                            absolute_number: Some(1),
                            ..Default::default()
                        },
                        ProviderEpisode {
                            season_number: 1,
                            episode_number: 2,
                            name: Some("The Sequel".into()),
                            provider_id: Some("stub-ep-102".into()),
                            absolute_number: Some(2),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
                ProviderSeason {
                    season_number: 2,
                    episode_count: Some(2),
                    provider_id: Some("stub-season-2".into()),
                    episodes: vec![
                        ProviderEpisode {
                            season_number: 2,
                            episode_number: 1,
                            name: Some("Arcade".into()),
                            provider_id: Some("stub-ep-201".into()),
                            absolute_number: Some(3),
                            ..Default::default()
                        },
                        ProviderEpisode {
                            season_number: 2,
                            episode_number: 2,
                            name: Some("Boss Fight".into()),
                            provider_id: Some("stub-ep-202".into()),
                            absolute_number: Some(4),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
                ProviderSeason {
                    season_number: 3,
                    episode_count: Some(1),
                    provider_id: Some("stub-season-3".into()),
                    episodes: vec![ProviderEpisode {
                        season_number: 3,
                        episode_number: 1,
                        name: Some("Missing Locally".into()),
                        provider_id: Some("stub-ep-301".into()),
                        absolute_number: Some(5),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        // Drive the write path directly (the same code the enrichment service
        // routes through) on a dedicated actor connection to the same file.
        let (mut actor, _actor_handle) = WriteActor::new(&db.db_path())
            .await
            .expect("actor connection");
        let result = actor
            .execute_enrich_show_full(show.id.clone(), lib.id.clone(), &metadata)
            .await
            .expect("enrich_show_full should succeed");

        assert_eq!(result.shows_updated, 1);
        assert_eq!(
            result.seasons_updated, 1,
            "only the local season-1 row exists"
        );
        assert_eq!(
            result.episodes_written, 4,
            "S1E1+S1E2 exact; S2E1→S1E3, S2E2→S1E4 via absolute fallback; S3E1 skipped (D3)"
        );

        // Exact matches landed as usual.
        let s1e1 =
            crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1a.clone())
                .await
                .expect("query S1E1 metadata")
                .expect("S1E1 metadata should be written");
        assert_eq!(s1e1.title, "Pilot");
        let s1e2 =
            crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1b.clone())
                .await
                .expect("query S1E2 metadata")
                .expect("S1E2 metadata should be written");
        assert_eq!(s1e2.title, "The Sequel");

        // The renumbered provider episodes landed on the N-th local files.
        let s1e3 =
            crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1c.clone())
                .await
                .expect("query S1E3 metadata")
                .expect("S1E3 metadata should be written via the absolute fallback");
        assert_eq!(s1e3.title, "Arcade");
        assert_eq!(s1e3.provider.as_deref(), Some("stub"));

        let s1e4 =
            crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1d.clone())
                .await
                .expect("query S1E4 metadata")
                .expect("S1E4 metadata should be written via the absolute fallback");
        assert_eq!(s1e4.title, "Boss Fight");

        // Provider ids recorded against the fallback-paired local files.
        for (item, key) in [
            (ep_1c.clone(), "stub-ep-201"),
            (ep_1d.clone(), "stub-ep-202"),
        ] {
            let rows = crate::models::provider_id::find_ids_for_entity(
                &pool,
                crate::models::provider_id::ProviderIdEntity::Episode,
                &item.to_string(),
            )
            .await
            .expect("episode provider ids");
            assert!(
                rows.iter()
                    .any(|r| r.provider == "stub" && r.provider_key == key),
                "fallback-paired episode {item} should carry provider-id row {key}"
            );
        }

        // The provider episode with no local file at all (S3E1) was skipped:
        // its provider id never reached the registry.
        let orphan: Vec<(String,)> = sqlx::query_as(
            "SELECT entity_id FROM provider_ids \
             WHERE provider = 'stub' AND provider_key = 'stub-ep-301'",
        )
        .fetch_all(&pool)
        .await
        .expect("query skipped provider id");
        assert!(
            orphan.is_empty(),
            "S3E1 has no local file — must be skipped (D3), never registered"
        );
    }

    /// D3-absolute fallback completeness guard: the 1-based absolute index is
    /// only trustworthy when the local episode sequence has no gaps. With a
    /// missing S1E3 the sorted position 3 is S1E4, so pairing provider S2E1
    /// (absolute 3) onto it would write metadata onto the wrong file — the
    /// guard must keep the D3 warn + skip instead.
    #[tokio::test]
    async fn enrich_show_full_absolute_fallback_skips_when_local_sequence_has_gaps() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        let show = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Gapped Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let s1 = test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season 1");

        // Local files: S1E1, S1E2, S1E4 — S1E3 is missing (a gap).
        let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/gap/s1e1.mkv").await;
        let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/gap/s1e2.mkv").await;
        let ep_1d = insert_episode_item(&handle, &lib.id, &s1.id, 4, "/gap/s1e4.mkv").await;

        // Provider S1E1/S1E2 match exactly; S2E1 (absolute 3) has no exact
        // match and, without the guard, would land on S1E4 (position 3).
        let metadata = ProviderMetadata {
            provider_id: "stub-tv-gap".into(),
            title: "Gapped Show".into(),
            media_type: ProviderMediaType::Tv,
            provider: "stub".into(),
            seasons: vec![
                ProviderSeason {
                    season_number: 1,
                    episode_count: Some(2),
                    provider_id: Some("stub-season-1".into()),
                    episodes: vec![
                        ProviderEpisode {
                            season_number: 1,
                            episode_number: 1,
                            name: Some("Pilot".into()),
                            provider_id: Some("stub-ep-101".into()),
                            absolute_number: Some(1),
                            ..Default::default()
                        },
                        ProviderEpisode {
                            season_number: 1,
                            episode_number: 2,
                            name: Some("The Sequel".into()),
                            provider_id: Some("stub-ep-102".into()),
                            absolute_number: Some(2),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
                ProviderSeason {
                    season_number: 2,
                    episode_count: Some(1),
                    provider_id: Some("stub-season-2".into()),
                    episodes: vec![ProviderEpisode {
                        season_number: 2,
                        episode_number: 1,
                        name: Some("Arcade".into()),
                        provider_id: Some("stub-ep-201".into()),
                        absolute_number: Some(3),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let (mut actor, _actor_handle) = WriteActor::new(&db.db_path())
            .await
            .expect("actor connection");
        let result = actor
            .execute_enrich_show_full(show.id.clone(), lib.id.clone(), &metadata)
            .await
            .expect("enrich_show_full should succeed");

        assert_eq!(
            result.episodes_written, 2,
            "exact matches only — the gapped absolute index must not pair S2E1 onto S1E4"
        );

        // Exact matches still landed as usual.
        let s1e1 =
            crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1a.clone())
                .await
                .expect("query S1E1 metadata")
                .expect("S1E1 metadata should be written");
        assert_eq!(s1e1.title, "Pilot");
        let s1e2 =
            crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1b.clone())
                .await
                .expect("query S1E2 metadata")
                .expect("S1E2 metadata should be written");
        assert_eq!(s1e2.title, "The Sequel");

        // S1E4 stays unenriched (the guard prevented the wrong write).
        let s1e4 =
            crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1d.clone())
                .await
                .expect("query S1E4 metadata");
        assert!(
            s1e4.is_none(),
            "S1E4 must stay unenriched when the local sequence has a gap"
        );

        // And the skipped provider episode never reached the registry.
        let orphan: Vec<(String,)> = sqlx::query_as(
            "SELECT entity_id FROM provider_ids \
             WHERE provider = 'stub' AND provider_key = 'stub-ep-201'",
        )
        .fetch_all(&pool)
        .await
        .expect("query skipped provider id");
        assert!(
            orphan.is_empty(),
            "S2E1 must be skipped (D3), never registered, when the index is untrustworthy"
        );
    }

    /// D3-absolute fallback specials guard: season-0 (Specials) episodes are
    /// excluded from the absolute sequence. Without the guard, local
    /// `S0E1, S0E2, S1E1..S1E3` would make absolute 4 map onto S1E2 — writing
    /// the provider's S2E1 metadata onto a regular episode's file. The guard
    /// keeps the D3 warn + skip instead.
    #[tokio::test]
    async fn enrich_show_full_absolute_fallback_never_maps_onto_specials() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        let show = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Specials Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let s0 = test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 0,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert specials season");
        let s1 = test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season 1");

        // Local files: two specials (S0E1, S0E2 — complete) + three regular
        // episodes (S1E1..S1E3 — complete). Both runs are consecutive, so the
        // completeness guard passes; only the specials exclusion keeps the
        // absolute index honest.
        insert_episode_item(&handle, &lib.id, &s0.id, 1, "/specials/s0e1.mkv").await;
        insert_episode_item(&handle, &lib.id, &s0.id, 2, "/specials/s0e2.mkv").await;
        let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/specials/s1e1.mkv").await;
        let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/specials/s1e2.mkv").await;
        insert_episode_item(&handle, &lib.id, &s1.id, 3, "/specials/s1e3.mkv").await;

        // Provider S1E1/S1E2 match exactly; S2E1 (absolute 4) has no exact
        // match. The regular-only sequence has only 3 entries, so absolute 4
        // is out of range — S2E1 must be skipped, never mapped onto S1E2
        // (which is what the raw 4th position would be with specials counted).
        let metadata = ProviderMetadata {
            provider_id: "stub-tv-specials".into(),
            title: "Specials Show".into(),
            media_type: ProviderMediaType::Tv,
            provider: "stub".into(),
            seasons: vec![
                ProviderSeason {
                    season_number: 1,
                    episode_count: Some(2),
                    provider_id: Some("stub-season-1".into()),
                    episodes: vec![
                        ProviderEpisode {
                            season_number: 1,
                            episode_number: 1,
                            name: Some("Pilot".into()),
                            provider_id: Some("stub-ep-101".into()),
                            absolute_number: Some(1),
                            ..Default::default()
                        },
                        ProviderEpisode {
                            season_number: 1,
                            episode_number: 2,
                            name: Some("The Sequel".into()),
                            provider_id: Some("stub-ep-102".into()),
                            absolute_number: Some(2),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
                ProviderSeason {
                    season_number: 2,
                    episode_count: Some(1),
                    provider_id: Some("stub-season-2".into()),
                    episodes: vec![ProviderEpisode {
                        season_number: 2,
                        episode_number: 1,
                        name: Some("Arcade".into()),
                        provider_id: Some("stub-ep-201".into()),
                        absolute_number: Some(4),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let (mut actor, _actor_handle) = WriteActor::new(&db.db_path())
            .await
            .expect("actor connection");
        let result = actor
            .execute_enrich_show_full(show.id.clone(), lib.id.clone(), &metadata)
            .await
            .expect("enrich_show_full should succeed");

        assert_eq!(
            result.episodes_written, 2,
            "exact matches only — specials must not shift the absolute index"
        );

        // S1E1 kept its own exact match.
        let s1e1 =
            crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1a.clone())
                .await
                .expect("query S1E1 metadata")
                .expect("S1E1 metadata should be written");
        assert_eq!(s1e1.title, "Pilot");

        // S1E2 keeps its own metadata (the exact match), NOT the provider's
        // S2E1 entry the raw index would have pointed at.
        let s1e2 =
            crate::models::media_metadata::find_optional_by_media_item_id(&pool, ep_1b.clone())
                .await
                .expect("query S1E2 metadata")
                .expect("S1E2 metadata should be written");
        assert_eq!(s1e2.title, "The Sequel");
        assert_ne!(s1e2.title, "Arcade");

        // The skipped provider episode never reached the registry.
        let orphan: Vec<(String,)> = sqlx::query_as(
            "SELECT entity_id FROM provider_ids \
             WHERE provider = 'stub' AND provider_key = 'stub-ep-201'",
        )
        .fetch_all(&pool)
        .await
        .expect("query skipped provider id");
        assert!(
            orphan.is_empty(),
            "S2E1 must be skipped (D3) when its absolute position is out of the regular range"
        );
    }
}
