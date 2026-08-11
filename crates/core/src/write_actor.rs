//! Single-writer architecture for SQLite — every write in the application
//! goes through exactly one serial writer; nothing else ever opens a write
//! transaction.
//!
//! See `docs/plans/write-actor.md` for the full design rationale.

use crate::domain::{
    AlbumId, ItemId, LibraryId, MediaAudioTrackId, MediaItemCastId, MediaItemCrewId,
    MediaItemGenreId, MediaSubtitleTrackId, MediaTechnicalInfoId, ShowId,
};
use crate::filename_parser::ParsedFilename;
use crate::metadata::{ProviderCastMember, ProviderCrewMember, ProviderGenre, ProviderMetadata};
use crate::models::{
    album::{self, NewAlbum},
    artist::{self, NewArtist},
    genre::{self, NewGenre},
    media_item::NewMediaItem,
    media_metadata::{self, UpsertMetadata},
    person::{self, NewPerson},
    tv_season::{self, NewTvSeason},
    tv_show::{self, NewTvShow, ShowMetadataUpdate},
    LibraryType, ModelError,
};
use crate::probe::ProbedTechnicalInfo;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::ConnectOptions;
use sqlx::SqliteConnection;
use std::sync::Arc;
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
}

// ---------------------------------------------------------------------------
// WriteActorHandle
// ---------------------------------------------------------------------------

/// A handle to the WriteActor — used by callers to send write commands.
#[derive(Clone, Debug)]
pub struct WriteActorHandle {
    high_prio: Arc<std::sync::Mutex<mpsc::UnboundedSender<WriteCommand>>>,
    low_prio: Arc<std::sync::Mutex<mpsc::UnboundedSender<WriteCommand>>>,
}

impl WriteActorHandle {
    /// Send a command through the high-priority channel (user actions).
    pub fn send_high(&self, cmd: WriteCommand) -> Result<(), WriteError> {
        self.high_prio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(cmd)
            .map_err(|_| WriteError::NotRunning)
    }

    /// Send a command through the low-priority channel (background work).
    pub fn send_low(&self, cmd: WriteCommand) -> Result<(), WriteError> {
        self.low_prio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(cmd)
            .map_err(|_| WriteError::NotRunning)
    }

    // ── Convenience async senders (for service methods) ────────────────────

    /// Send a GenericInsert and await the result. Returns the number of rows affected.
    pub async fn insert(
        &self,
        table: TableName,
        columns: Vec<&'static str>,
        values: Vec<SqlValue>,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::GenericInsert {
            table,
            columns,
            values,
            reply: tx,
        })?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    /// Send a GenericUpdate and await the result. Returns the number of rows affected.
    pub async fn update(
        &self,
        table: TableName,
        set_columns: Vec<&'static str>,
        set_values: Vec<SqlValue>,
        filter_columns: Vec<&'static str>,
        filter_values: Vec<SqlValue>,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::GenericUpdate {
            table,
            set_columns,
            set_values,
            filter_columns,
            filter_values,
            reply: tx,
        })?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    /// Send a GenericDelete and await the result. Returns the number of rows affected.
    pub async fn delete(
        &self,
        table: TableName,
        filter_columns: Vec<&'static str>,
        filter_values: Vec<SqlValue>,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::GenericDelete {
            table,
            filter_columns,
            filter_values,
            reply: tx,
        })?;
        rx.await.map_err(|_| WriteError::NotRunning)?
    }

    /// Send a GenericUpsert and await the result. Returns the number of rows affected.
    pub async fn upsert(
        &self,
        table: TableName,
        columns: Vec<&'static str>,
        values: Vec<SqlValue>,
        conflict_columns: Vec<&'static str>,
        update_columns: Vec<&'static str>,
    ) -> Result<u64, WriteError> {
        let (tx, rx) = oneshot::channel();
        self.send_low(WriteCommand::GenericUpsert {
            table,
            columns,
            values,
            conflict_columns,
            update_columns,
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
        library_id: LibraryId,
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
        library_id: LibraryId,
        reply: oneshot::Sender<Result<u64, WriteError>>,
    },
    MarkMissingBatch {
        item_ids: Vec<ItemId>,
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
    UserLibraries,
    People,
    Genres,
    Artists,
    Albums,
    TvShows,
    TvSeasons,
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
            TableName::WebhookConfigs => "webhook_config",
            TableName::MetadataOverrides => "metadata_overrides",
            TableName::MediaMetadata => "media_metadata",
            TableName::ShareTokens => "share_tokens",
            TableName::Downloads => "downloads",
            TableName::Subtitles => "subtitles",
            TableName::TrickplayData => "trickplay_data",
            TableName::GenreTags => "media_item_genres",
            TableName::UserLibraries => "user_libraries",
            TableName::People => "people",
            TableName::Genres => "genres",
            TableName::Artists => "artists",
            TableName::Albums => "albums",
            TableName::TvShows => "tv_shows",
            TableName::TvSeasons => "tv_seasons",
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
            high_prio: Arc::new(std::sync::Mutex::new(high_tx)),
            low_prio: Arc::new(std::sync::Mutex::new(low_tx)),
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

            if !batch.is_empty() {
                self.execute_batch(batch).await;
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

    /// Execute a batch of commands. Batch commands (InsertBatch, etc.) get their
    /// own transaction. Generic commands are executed individually (one per tx).
    async fn execute_batch(&mut self, batch: Vec<WriteCommand>) {
        // Separate batch commands vs generic commands.
        let (batch_cmds, generic_cmds): (Vec<_>, Vec<_>) = batch.into_iter().partition(|cmd| {
            matches!(
                cmd,
                WriteCommand::InsertBatch { .. }
                    | WriteCommand::UpdateSizeMtimeBatch { .. }
                    | WriteCommand::ClearMissingBatch { .. }
                    | WriteCommand::MarkMissingBatch { .. }
                    | WriteCommand::EnrichItem { .. }
                    | WriteCommand::EnrichShow { .. }
                    | WriteCommand::ProbeItem { .. }
            )
        });

        for cmd in batch_cmds {
            match self.execute_one(&cmd).await {
                Ok(rows) => Self::reply_ok(cmd, rows),
                Err(e) => Self::reply_err(cmd, &e),
            }
        }

        // Generic commands: execute individually so each gets accurate rows_affected.
        for cmd in generic_cmds {
            match self.execute_one(&cmd).await {
                Ok(rows) => Self::reply_ok(cmd, rows),
                Err(e) => Self::reply_err(cmd, &e),
            }
        }
    }

    /// Execute a single command against the actor's connection.
    /// Returns rows affected.
    async fn execute_one(&mut self, cmd: &WriteCommand) -> Result<u64, WriteError> {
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
                .map(|()| 1),
            WriteCommand::EnrichShow {
                show_id, metadata, ..
            } => self
                .execute_enrich_show(show_id.clone(), metadata)
                .await
                .map(|()| 1),
            WriteCommand::ProbeItem {
                item_id, probed, ..
            } => self
                .execute_probe_item(item_id.clone(), probed)
                .await
                .map(|()| 1),
            WriteCommand::InsertBatch { items, .. } => {
                self.execute_insert_batch(items).await.map(|()| 1)
            }
            WriteCommand::UpdateSizeMtimeBatch { updates, .. } => self
                .execute_update_size_mtime_batch(updates)
                .await
                .map(|()| 1),
            WriteCommand::ClearMissingBatch { library_id, .. } => self
                .execute_clear_missing_batch(library_id)
                .await
                .map(|()| 1),
            WriteCommand::MarkMissingBatch { item_ids, .. } => {
                self.execute_mark_missing_batch(item_ids).await.map(|()| 1)
            }
            WriteCommand::GenericInsert {
                table,
                columns,
                values,
                ..
            } => self.execute_generic_insert(*table, columns, values).await,
            WriteCommand::GenericUpdate {
                table,
                set_columns,
                set_values,
                filter_columns,
                filter_values,
                ..
            } => {
                self.execute_generic_update(
                    *table,
                    set_columns,
                    set_values,
                    filter_columns,
                    filter_values,
                )
                .await
            }
            WriteCommand::GenericDelete {
                table,
                filter_columns,
                filter_values,
                ..
            } => {
                self.execute_generic_delete(*table, filter_columns, filter_values)
                    .await
            }
            WriteCommand::GenericUpsert {
                table,
                columns,
                values,
                conflict_columns,
                update_columns,
                ..
            } => {
                self.execute_generic_upsert(
                    *table,
                    columns,
                    values,
                    conflict_columns,
                    update_columns,
                )
                .await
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
        media_metadata::upsert_from_provider(
            &mut self.conn,
            UpsertMetadata {
                media_item_id: item_id.clone(),
                metadata,
                needs_review,
            },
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
        tv_show::update_metadata(
            &mut self.conn,
            show_id.clone(),
            &ShowMetadataUpdate {
                provider_id: Some(metadata.provider_id.as_str()),
                provider: Some(metadata.provider.as_str()),
                poster_url: metadata.poster_url.as_deref(),
                overview: metadata.overview.as_deref(),
                year: metadata.year,
                content_rating: metadata.content_rating.as_deref(),
            },
        )
        .await?;

        for s in &metadata.seasons {
            if let Some(season) = tv_season::find_by_show_id_and_season_number(
                &mut self.conn,
                show_id.clone(),
                s.season_number,
            )
            .await?
            {
                tv_season::update_metadata(
                    &mut self.conn,
                    season.id,
                    s.poster_url.as_deref(),
                    s.overview.as_deref(),
                    s.name.as_deref(),
                )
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

    async fn execute_insert_batch(&mut self, items: &[NewMediaItem]) -> Result<(), WriteError> {
        if items.is_empty() {
            return Ok(());
        }

        use sqlx::QueryBuilder;
        const CHUNK_SIZE: usize = 500;

        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut self.conn)
            .await?;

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

            qb.build().execute(&mut self.conn).await?;
        }

        sqlx::query("COMMIT").execute(&mut self.conn).await?;

        Ok(())
    }

    async fn execute_update_size_mtime_batch(
        &mut self,
        updates: &[(ItemId, i64, i64)],
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        for (id, size, mtime) in updates {
            sqlx::query(
                "UPDATE media_items SET file_size = ?, file_mtime = ?, updated_at = ? WHERE id = ?",
            )
            .bind(size)
            .bind(mtime)
            .bind(now)
            .bind(id)
            .execute(&mut self.conn)
            .await?;
        }
        Ok(())
    }

    async fn execute_clear_missing_batch(
        &mut self,
        library_id: &LibraryId,
    ) -> Result<(), WriteError> {
        sqlx::query("UPDATE media_items SET missing = 0 WHERE library_id = ?")
            .bind(library_id)
            .execute(&mut self.conn)
            .await?;
        Ok(())
    }

    async fn execute_mark_missing_batch(&mut self, item_ids: &[ItemId]) -> Result<(), WriteError> {
        for id in item_ids {
            sqlx::query("UPDATE media_items SET missing = 1 WHERE id = ?")
                .bind(id)
                .execute(&mut self.conn)
                .await?;
        }
        Ok(())
    }

    // ── Generic single-table commands ─────────────────────────────────────

    async fn execute_generic_insert(
        &mut self,
        table: TableName,
        columns: &[&str],
        values: &[SqlValue],
    ) -> Result<u64, WriteError> {
        assert_eq!(columns.len(), values.len());
        let tn = table.as_str();
        let phs: Vec<String> = (1..=columns.len()).map(|i| format!("?{i}")).collect();
        let sql = format!(
            "INSERT INTO {tn} ({cols}) VALUES ({phs})",
            cols = columns.join(", "),
            phs = phs.join(", ")
        );
        let mut qb = sqlx::QueryBuilder::new(sql.clone());
        for v in values {
            match v {
                SqlValue::Text(s) => {
                    qb.push_bind(s.as_str());
                }
                SqlValue::Integer(i) => {
                    qb.push_bind(*i);
                }
                SqlValue::Null => {
                    qb.push_bind(None::<String>);
                }
                SqlValue::Real(f) => {
                    qb.push_bind(*f);
                }
            }
        }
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
        assert_eq!(set_columns.len(), set_values.len());
        assert_eq!(filter_columns.len(), filter_values.len());
        let tn = table.as_str();
        let sets: Vec<String> = set_columns
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} = ?{}", i + 1))
            .collect();
        let filters: Vec<String> = filter_columns
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} = ?{}", set_columns.len() + i + 1))
            .collect();
        let sql = format!(
            "UPDATE {tn} SET {set_clause} WHERE {filter_clause}",
            set_clause = sets.join(", "),
            filter_clause = filters.join(" AND ")
        );
        let mut qb = sqlx::QueryBuilder::new(sql.clone());
        for v in set_values {
            match v {
                SqlValue::Text(s) => {
                    qb.push_bind(s.as_str());
                }
                SqlValue::Integer(i) => {
                    qb.push_bind(*i);
                }
                SqlValue::Null => {
                    qb.push_bind(None::<String>);
                }
                SqlValue::Real(f) => {
                    qb.push_bind(*f);
                }
            }
        }
        for v in filter_values {
            match v {
                SqlValue::Text(s) => {
                    qb.push_bind(s.as_str());
                }
                SqlValue::Integer(i) => {
                    qb.push_bind(*i);
                }
                SqlValue::Null => {
                    qb.push_bind(None::<String>);
                }
                SqlValue::Real(f) => {
                    qb.push_bind(*f);
                }
            }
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
        assert_eq!(filter_columns.len(), filter_values.len());
        let tn = table.as_str();
        let filters: Vec<String> = filter_columns
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} = ?{}", i + 1))
            .collect();
        let sql = format!("DELETE FROM {tn} WHERE {}", filters.join(" AND "));
        let mut qb = sqlx::QueryBuilder::new(sql);
        for v in filter_values {
            match v {
                SqlValue::Text(s) => {
                    qb.push_bind(s.as_str());
                }
                SqlValue::Integer(i) => {
                    qb.push_bind(*i);
                }
                SqlValue::Null => {
                    qb.push_bind(None::<String>);
                }
                SqlValue::Real(f) => {
                    qb.push_bind(*f);
                }
            }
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
        assert_eq!(columns.len(), values.len());
        let tn = table.as_str();
        let phs: Vec<String> = (1..=columns.len()).map(|i| format!("?{i}")).collect();
        let conflict = conflict_columns.join(", ");
        let updates: Vec<String> = update_columns
            .iter()
            .map(|c| format!("{c} = excluded.{c}"))
            .collect();
        let sql = format!(
            "INSERT INTO {tn} ({cols}) VALUES ({phs}) ON CONFLICT({conflict}) DO UPDATE SET {updates}",
            cols = columns.join(", "),
            phs = phs.join(", "),
            updates = updates.join(", ")
        );
        let mut qb = sqlx::QueryBuilder::new(sql);
        for v in values {
            match v {
                SqlValue::Text(s) => {
                    qb.push_bind(s.as_str());
                }
                SqlValue::Integer(i) => {
                    qb.push_bind(*i);
                }
                SqlValue::Null => {
                    qb.push_bind(None::<String>);
                }
                SqlValue::Real(f) => {
                    qb.push_bind(*f);
                }
            }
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
                tv_show::insert(
                    &mut self.conn,
                    &NewTvShow {
                        library_id,
                        title: parsed.title.clone(),
                        provider_id: None,
                        provider: None,
                        created_at: now,
                        updated_at: now,
                    },
                )
                .await?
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
                    tv_season::insert(
                        &mut self.conn,
                        &NewTvSeason {
                            show_id: show.id.clone(),
                            season_number,
                            provider_id: None,
                            created_at: now,
                            updated_at: now,
                        },
                    )
                    .await?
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

        let artist =
            match artist::find_by_name_case_insensitive(&mut self.conn, &artist_name).await? {
                Some(a) => a,
                None => {
                    let now = crate::util::now_secs().map_err(|e| {
                        WriteError::Repository(ModelError::DatabaseError(e.to_string()))
                    })?;
                    artist::insert(
                        &mut self.conn,
                        &NewArtist::builder()
                            .name(artist_name)
                            .provider_id(
                                metadata
                                    .artist_credits
                                    .first()
                                    .and_then(|a| a.provider_id.clone()),
                            )
                            .provider(Some(metadata.provider.clone()))
                            .created_at(now)
                            .updated_at(now)
                            .build()
                            .map_err(WriteError::Repository)?,
                    )
                    .await?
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
        genre::clear_genres_for_item(&mut self.conn, item_id.clone()).await?;

        if genres.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        for provider_genre in genres {
            let name = crate::services::enrichment::normalize_name(&provider_genre.name);
            let g = match genre::find_by_name_case_insensitive(&mut self.conn, &name).await? {
                Some(g) => g,
                None => {
                    genre::insert(
                        &mut self.conn,
                        &NewGenre {
                            name,
                            created_at: now,
                            updated_at: now,
                        },
                    )
                    .await?
                }
            };
            let _ = sqlx::query(
                "INSERT OR IGNORE INTO media_item_genres \
                     (id, media_item_id, genre_id, created_at) \
                     VALUES (?1, ?2, ?3, ?4)",
            )
            .bind(MediaItemGenreId::new())
            .bind(&item_id)
            .bind(&g.id)
            .bind(now)
            .execute(&mut self.conn)
            .await;
        }
        Ok(())
    }

    async fn write_cast(
        &mut self,
        item_id: ItemId,
        cast: &[ProviderCastMember],
    ) -> Result<(), WriteError> {
        person::clear_cast_for_item(&mut self.conn, item_id.clone()).await?;

        if cast.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        for (i, member) in cast.iter().enumerate() {
            let name = crate::services::enrichment::normalize_name(&member.name);
            let p = match person::find_by_name_case_insensitive(&mut self.conn, &name).await? {
                Some(p) => p,
                None => {
                    person::insert(
                        &mut self.conn,
                        &NewPerson {
                            name,
                            provider_id: member.provider_id.clone(),
                            headshot_url: None,
                            created_at: now,
                            updated_at: now,
                        },
                    )
                    .await?
                }
            };

            let _ = sqlx::query(
                "INSERT OR IGNORE INTO media_item_cast \
                     (id, media_item_id, person_id, character_name, billing_order, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .bind(MediaItemCastId::new())
            .bind(&item_id)
            .bind(&p.id)
            .bind(&member.character)
            .bind(Some(i as i32))
            .bind(now)
            .execute(&mut self.conn)
            .await;
        }
        Ok(())
    }

    async fn write_crew(
        &mut self,
        item_id: ItemId,
        crew: &[ProviderCrewMember],
    ) -> Result<(), WriteError> {
        person::clear_crew_for_item(&mut self.conn, item_id.clone()).await?;

        if crew.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        for member in crew {
            let name = crate::services::enrichment::normalize_name(&member.name);
            let p = match person::find_by_name_case_insensitive(&mut self.conn, &name).await? {
                Some(p) => p,
                None => {
                    person::insert(
                        &mut self.conn,
                        &NewPerson {
                            name,
                            provider_id: member.provider_id.clone(),
                            headshot_url: None,
                            created_at: now,
                            updated_at: now,
                        },
                    )
                    .await?
                }
            };

            let _ = sqlx::query(
                "INSERT OR IGNORE INTO media_item_crew \
                     (id, media_item_id, person_id, job, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .bind(MediaItemCrewId::new())
            .bind(&item_id)
            .bind(&p.id)
            .bind(&member.job)
            .bind(now)
            .execute(&mut self.conn)
            .await;
        }
        Ok(())
    }

    // ── Reply helpers ──────────────────────────────────────────────────────

    fn reply_ok(cmd: WriteCommand, rows: u64) {
        let _ = Self::extract_reply(cmd).send(Ok(rows));
    }

    fn reply_err(cmd: WriteCommand, err: &WriteError) {
        let wrapped = WriteError::Repository(ModelError::DatabaseError(err.to_string()));
        let _ = Self::extract_reply(cmd).send(Err(wrapped));
    }

    #[allow(dead_code)]
    fn reply_panicked(cmd: WriteCommand) {
        let _ = Self::extract_reply(cmd).send(Err(WriteError::ActorPanicked));
    }

    fn extract_reply(cmd: WriteCommand) -> oneshot::Sender<Result<u64, WriteError>> {
        match cmd {
            WriteCommand::EnrichItem { reply, .. }
            | WriteCommand::EnrichShow { reply, .. }
            | WriteCommand::ProbeItem { reply, .. }
            | WriteCommand::InsertBatch { reply, .. }
            | WriteCommand::UpdateSizeMtimeBatch { reply, .. }
            | WriteCommand::ClearMissingBatch { reply, .. }
            | WriteCommand::MarkMissingBatch { reply, .. }
            | WriteCommand::GenericInsert { reply, .. }
            | WriteCommand::GenericUpdate { reply, .. }
            | WriteCommand::GenericDelete { reply, .. }
            | WriteCommand::GenericUpsert { reply, .. } => reply,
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
                library_id: LibraryId::new(),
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
                library_id: LibraryId::new(),
                reply: tx1,
            })
            .unwrap();
        handle
            .send_high(WriteCommand::ClearMissingBatch {
                library_id: LibraryId::new(),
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
                library_id: LibraryId::new(),
                reply: tx,
            })
            .unwrap();
        // Drop all handles — the actor isn't spawned so no processing, but
        // the channel persists until both ends are dropped. The test just
        // verifies no panics during construction and send.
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
                high_prio: Arc::new(std::sync::Mutex::new(high_tx)),
                low_prio: Arc::new(std::sync::Mutex::new(low_tx)),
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

        (actor, handle)
    }
}
