//! Single-writer architecture for SQLite — every write in the application
//! goes through exactly one serial writer; nothing else ever opens a write
//! transaction.
//!
//! See `docs/plans/write-actor.md` for the full design rationale.

use crate::domain::{
    AlbumId, ArtistId, GenreId, ItemId, LibraryId, MediaAudioTrackId, MediaItemCastId,
    MediaItemCrewId, MediaItemGenreId, MediaMetadataId, MediaSubtitleTrackId, MediaTechnicalInfoId,
    PersonId, SeasonId, ShowId,
};
use crate::filename_parser::ParsedFilename;
use crate::metadata::{ProviderCastMember, ProviderCrewMember, ProviderGenre, ProviderMetadata};
use crate::models::{
    album::{self, NewAlbum},
    artist::{self, Artist},
    genre::{self},
    media_item::NewMediaItem,
    person::{self},
    tv_season::{self, TvSeason},
    tv_show::{self, TvShow},
    LibraryType, ModelError,
};
use crate::probe::ProbedTechnicalInfo;
use futures_util::FutureExt;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::ConnectOptions;
use sqlx::SqliteConnection;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};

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
    ProbeItem {
        item_id: ItemId,
        library_id: LibraryId,
        probed: Box<ProbedTechnicalInfo>,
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
    Genres,
    Artists,
    Albums,
    TvShows,
    TvSeasons,
    AppSettings,
    Backups,
    ScanSchedules,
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
            TableName::Genres => "genres",
            TableName::Artists => "artists",
            TableName::Albums => "albums",
            TableName::TvShows => "tv_shows",
            TableName::TvSeasons => "tv_seasons",
            TableName::AppSettings => "app_settings",
            TableName::Backups => "backups",
            TableName::ScanSchedules => "scan_schedules",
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
}

// ---------------------------------------------------------------------------
// WriteActor
// ---------------------------------------------------------------------------

/// Typed reply payload of `ScaffoldTvHierarchy`: a
/// `(normalized_title, season_number) → SeasonId` map.
type ScaffoldMap = std::collections::HashMap<(String, i64), SeasonId>;

/// Result of a single `WriteCommand` execution: either a row-count (the
/// common case) or a typed `ScaffoldTvHierarchy` map.
enum CommandOutcome {
    Rows(u64),
    Scaffold(ScaffoldMap),
}

/// Type-erased reply channel for a `WriteCommand`. Commands that return a
/// typed value (currently only `ScaffoldTvHierarchy`) carry a different reply
/// payload than the common `Result<u64, WriteError>`.
enum ReplyChannel {
    Rows(oneshot::Sender<Result<u64, WriteError>>),
    Scaffold(oneshot::Sender<Result<ScaffoldMap, WriteError>>),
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
            WriteCommand::ProbeItem {
                item_id, probed, ..
            } => self
                .execute_probe_item(item_id.clone(), probed)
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
        // 1. Upsert media_metadata.
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        sqlx::query(
            "INSERT INTO media_metadata \
                 (id, media_item_id, title, year, runtime, overview, poster_url, \
                  provider_id, provider, release_date, vote_average, vote_count, \
                  content_rating, needs_review, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
                 ON CONFLICT(media_item_id) DO UPDATE SET \
                 title = excluded.title, \
                 year = excluded.year, \
                 runtime = excluded.runtime, \
                 overview = excluded.overview, \
                 poster_url = excluded.poster_url, \
                 provider_id = excluded.provider_id, \
                 provider = excluded.provider, \
                 release_date = excluded.release_date, \
                 vote_average = excluded.vote_average, \
                 vote_count = excluded.vote_count, \
                 content_rating = excluded.content_rating, \
                 needs_review = excluded.needs_review, \
                 updated_at = excluded.updated_at",
        )
        .bind(MediaMetadataId::new())
        .bind(item_id.clone())
        .bind(&metadata.title)
        .bind(metadata.year)
        .bind(metadata.runtime)
        .bind(&metadata.overview)
        .bind(&metadata.poster_url)
        .bind(Some(&metadata.provider_id))
        .bind(Some(&metadata.provider))
        .bind(&metadata.release_date)
        .bind(metadata.vote_average)
        .bind(metadata.vote_count)
        .bind(metadata.content_rating.as_deref())
        .bind(needs_review)
        .bind(now)
        .bind(now)
        .execute(&mut self.conn)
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

        self.write_genres(item_id.clone(), &metadata.genres).await?;
        self.write_cast(item_id.clone(), &metadata.cast).await?;
        self.write_crew(item_id, &metadata.crew).await?;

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
        .bind(Some(metadata.provider_id.as_str()))
        .bind(Some(metadata.provider.as_str()))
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
                 (id, media_item_id, container, video_codec, audio_codec, \
                  resolution_width, resolution_height, duration_seconds, \
                  created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
                 ON CONFLICT(media_item_id) DO UPDATE SET \
                 container = excluded.container, \
                 video_codec = excluded.video_codec, \
                 audio_codec = excluded.audio_codec, \
                 resolution_width = excluded.resolution_width, \
                 resolution_height = excluded.resolution_height, \
                 duration_seconds = excluded.duration_seconds, \
                 updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(&item_id)
        .bind(&probed.container)
        .bind(&probed.video_codec)
        .bind(&probed.audio_codec)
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

    /// Delete a library and every database row that references it or its
    /// media items, in FK order. Mirrors `library::delete_cascade`.
    async fn execute_delete_library(&mut self, library_id: &LibraryId) -> Result<(), WriteError> {
        let statements = [
            "DELETE FROM share_tokens WHERE library_id = ?1 \
                 OR item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM metadata_overrides \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_metadata \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_items WHERE library_id = ?1",
            "DELETE FROM tv_seasons \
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
            "DELETE FROM share_tokens WHERE item_id = ?1",
            "DELETE FROM metadata_overrides WHERE media_item_id = ?1",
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
        let show_name = crate::services::enrichment::normalize_name(&parsed.title);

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
                    overview: None,
                    year: None,
                    content_rating: None,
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
                        overview: None,
                        name: None,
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
            .map(|a| crate::services::enrichment::normalize_name(&a.name))
            .or_else(|| {
                parsed
                    .artist_hint
                    .as_ref()
                    .map(|n| crate::services::enrichment::normalize_name(n))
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
            Some(hint) => crate::services::enrichment::normalize_name(hint),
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

    async fn write_genres(
        &mut self,
        item_id: ItemId,
        genres: &[ProviderGenre],
    ) -> Result<(), WriteError> {
        sqlx::query("DELETE FROM media_item_genres WHERE media_item_id = ?1")
            .bind(item_id.clone())
            .execute(&mut self.conn)
            .await?;

        if genres.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // Normalize + dedupe names, then batch-resolve existing genres.
        let names: Vec<String> = genres
            .iter()
            .map(|g| crate::services::enrichment::normalize_name(&g.name))
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();

        let existing = genre::find_by_names(&mut self.conn, &names).await?;
        let mut id_by_name: std::collections::HashMap<String, GenreId> =
            existing.into_iter().map(|g| (g.name, g.id)).collect();

        // Insert any missing genres in a single multi-row statement.
        let mut new_rows: Vec<(GenreId, String)> = Vec::new();
        for name in &names {
            if id_by_name.contains_key(name) {
                continue;
            }
            let id = GenreId::new();
            id_by_name.insert(name.clone(), id.clone());
            new_rows.push((id, name.clone()));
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

        // Tag the item in a single multi-row statement.
        let ordered_ids: Vec<GenreId> = names
            .iter()
            .map(|n| id_by_name.get(n.as_str()).cloned())
            .collect::<Option<_>>()
            .ok_or_else(|| WriteError::InvalidCommand("genre id missing after insert".into()))?;

        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_genres (id, media_item_id, genre_id, created_at) ",
        );
        qb.push_values(ordered_ids.iter(), |mut b, genre_id| {
            b.push_bind(MediaItemGenreId::new())
                .push_bind(item_id.clone())
                .push_bind(genre_id.clone())
                .push_bind(now);
        });
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }

    async fn write_cast(
        &mut self,
        item_id: ItemId,
        cast: &[ProviderCastMember],
    ) -> Result<(), WriteError> {
        sqlx::query("DELETE FROM media_item_cast WHERE media_item_id = ?1")
            .bind(item_id.clone())
            .execute(&mut self.conn)
            .await?;

        if cast.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // Normalize + dedupe person names, remembering the first member's
        // provider_id + headshot_url for any newly-inserted person. The
        // normalized names are kept in original member order so the credit
        // pass below never re-normalizes.
        let mut names: Vec<String> = Vec::new();
        let mut normalized: Vec<String> = Vec::with_capacity(cast.len());
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut first_by_name: std::collections::HashMap<String, (Option<String>, Option<String>)> =
            std::collections::HashMap::new();
        for member in cast {
            let name = crate::services::enrichment::normalize_name(&member.name);
            if seen.insert(name.clone()) {
                first_by_name.insert(
                    name.clone(),
                    (member.provider_id.clone(), member.image_url.clone()),
                );
                names.push(name.clone());
            }
            normalized.push(name);
        }

        let existing = person::find_by_names(&mut self.conn, &names).await?;
        let mut id_by_name: std::collections::HashMap<String, PersonId> =
            existing.into_iter().map(|p| (p.name, p.id)).collect();

        // Insert missing persons in a single multi-row statement.
        let mut new_rows: Vec<(PersonId, String, Option<String>, Option<String>)> = Vec::new();
        for name in &names {
            if id_by_name.contains_key(name) {
                continue;
            }
            let id = PersonId::new();
            let (provider_id, headshot_url) = first_by_name
                .get(name.as_str())
                .cloned()
                .unwrap_or((None, None));
            id_by_name.insert(name.clone(), id.clone());
            new_rows.push((id, name.clone(), provider_id, headshot_url));
        }

        if !new_rows.is_empty() {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO people (id, name, provider_id, headshot_url, created_at, updated_at) ",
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

        // Resolve person ids in original member order (preserving billing).
        let mut credits: Vec<(PersonId, Option<String>, Option<i64>)> =
            Vec::with_capacity(cast.len());
        for (member, name) in cast.iter().zip(&normalized) {
            let person_id = id_by_name.get(name).cloned().ok_or_else(|| {
                WriteError::InvalidCommand(format!("person id missing for {name}"))
            })?;
            credits.push((person_id, member.character.clone(), member.order));
        }

        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_cast (id, media_item_id, person_id, character_name, billing_order, created_at) ",
        );
        qb.push_values(credits.iter(), |mut b, (person_id, character, order)| {
            b.push_bind(MediaItemCastId::new())
                .push_bind(item_id.clone())
                .push_bind(person_id.clone())
                .push_bind(character.clone())
                .push_bind(*order)
                .push_bind(now);
        });
        qb.build().execute(&mut self.conn).await?;

        Ok(())
    }

    async fn write_crew(
        &mut self,
        item_id: ItemId,
        crew: &[ProviderCrewMember],
    ) -> Result<(), WriteError> {
        sqlx::query("DELETE FROM media_item_crew WHERE media_item_id = ?1")
            .bind(item_id.clone())
            .execute(&mut self.conn)
            .await?;

        if crew.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        // Normalize + dedupe person names, remembering the first member's
        // provider_id + headshot_url for any newly-inserted person. The
        // normalized names are kept in original member order so the credit
        // pass below never re-normalizes.
        let mut names: Vec<String> = Vec::new();
        let mut normalized: Vec<String> = Vec::with_capacity(crew.len());
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut first_by_name: std::collections::HashMap<String, (Option<String>, Option<String>)> =
            std::collections::HashMap::new();
        for member in crew {
            let name = crate::services::enrichment::normalize_name(&member.name);
            if seen.insert(name.clone()) {
                first_by_name.insert(
                    name.clone(),
                    (member.provider_id.clone(), member.image_url.clone()),
                );
                names.push(name.clone());
            }
            normalized.push(name);
        }

        let existing = person::find_by_names(&mut self.conn, &names).await?;
        let mut id_by_name: std::collections::HashMap<String, PersonId> =
            existing.into_iter().map(|p| (p.name, p.id)).collect();

        // Insert missing persons in a single multi-row statement.
        let mut new_rows: Vec<(PersonId, String, Option<String>, Option<String>)> = Vec::new();
        for name in &names {
            if id_by_name.contains_key(name) {
                continue;
            }
            let id = PersonId::new();
            let (provider_id, headshot_url) = first_by_name
                .get(name.as_str())
                .cloned()
                .unwrap_or((None, None));
            id_by_name.insert(name.clone(), id.clone());
            new_rows.push((id, name.clone(), provider_id, headshot_url));
        }

        if !new_rows.is_empty() {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO people (id, name, provider_id, headshot_url, created_at, updated_at) ",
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

        // Resolve person ids in original member order.
        let mut credits: Vec<(PersonId, String)> = Vec::with_capacity(crew.len());
        for (member, name) in crew.iter().zip(&normalized) {
            let person_id = id_by_name.get(name).cloned().ok_or_else(|| {
                WriteError::InvalidCommand(format!("person id missing for {name}"))
            })?;
            credits.push((person_id, member.job.clone()));
        }

        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "INSERT OR IGNORE INTO media_item_crew (id, media_item_id, person_id, job, created_at) ",
        );
        qb.push_values(credits.iter(), |mut b, (person_id, job)| {
            b.push_bind(MediaItemCrewId::new())
                .push_bind(item_id.clone())
                .push_bind(person_id.clone())
                .push_bind(job.clone())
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
        }
    }

    fn reply_scaffold_ok(cmd: WriteCommand, map: ScaffoldMap) {
        match Self::extract_reply(cmd) {
            ReplyChannel::Scaffold(tx) => {
                let _ = tx.send(Ok(map));
            }
            ReplyChannel::Rows(_) => unreachable!("rows command uses reply_ok"),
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
        }
    }

    fn extract_reply(cmd: WriteCommand) -> ReplyChannel {
        match cmd {
            WriteCommand::ScaffoldTvHierarchy { reply, .. } => ReplyChannel::Scaffold(reply),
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
            | WriteCommand::DeleteLibrary { reply, .. }
            | WriteCommand::DeleteItem { reply, .. }
            | WriteCommand::GenericInsert { reply, .. }
            | WriteCommand::GenericUpdate { reply, .. }
            | WriteCommand::GenericDelete { reply, .. }
            | WriteCommand::GenericUpsert { reply, .. } => ReplyChannel::Rows(reply),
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

        (actor, handle)
    }
}
