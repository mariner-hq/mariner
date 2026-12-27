//! Database lifecycle: pool creation, migration application.

use sha2::Digest;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::Path;
use std::time::Duration;
use thiserror::Error;
use tracing::warn;

#[cfg(test)]
use crate::{ArtistId, LibraryId, models};

/// Embedded at compile time; the path is relative to the crate root, so
/// `../../migrations` reaches the workspace-root `migrations/` directory.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Embedded migrations for the events sidecar database. The subdirectory keeps
/// the main migrator from seeing these files.
pub static EVENTS_MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations/events");

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum DbError {
    #[error("failed to create database pool: {0}")]
    PoolError(#[from] sqlx::Error),

    #[error("migration failed: {0}")]
    MigrationError(#[source] Box<dyn std::error::Error + Send + Sync>),

    #[error("genre catalog sync failed: {0}")]
    GenreCatalogSync(#[from] crate::models::ModelError),

    #[error("foreign key enforcement is disabled (PRAGMA foreign_keys != 1)")]
    ForeignKeysDisabled,

    #[error(
        "events database {path} predates the migration ledger; delete that file \
         (and its -wal/-shm siblings) to start with a fresh events database"
    )]
    LegacyEventsDatabase { path: String },
}

/// Shared SQLite connection options for file-backed pools and the writer.
///
/// `foreign_keys` is deliberately set here rather than relying on the sqlx
/// default: RESTRICT/CASCADE integrity is a connection-level setting and must
/// not silently disappear if the dependency changes its defaults.
pub(crate) fn sqlite_connect_options(path: &Path, create_if_missing: bool) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(create_if_missing)
        .pragma("journal_mode", "WAL")
        .pragma("synchronous", "NORMAL")
        .pragma("foreign_keys", "ON")
        .busy_timeout(Duration::from_secs(5))
}

/// In-memory counterpart for tests, keeping the same foreign-key policy.
#[cfg(any(test, feature = "test-utils"))]
pub(crate) fn sqlite_memory_options() -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(":memory:")
        .in_memory(true)
        .pragma("foreign_keys", "ON")
        .busy_timeout(Duration::from_secs(5))
}

/// Fail startup when a connection does not report foreign-key enforcement.
///
/// This samples one pooled connection as a boot smoke check; the shared
/// connect options set the pragma for every connection, and tests verify
/// multiple pool connections and the writer.
async fn assert_foreign_keys_enabled(pool: &SqlitePool) -> Result<(), DbError> {
    let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(pool)
        .await?;
    if enabled != 1 {
        return Err(DbError::ForeignKeysDisabled);
    }
    Ok(())
}

async fn table_exists(pool: &SqlitePool, name: &str) -> Result<bool, DbError> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1")
            .bind(name)
            .fetch_one(pool)
            .await?;
    Ok(count > 0)
}

/// Connection-pool sizing and timeout policy.
///
/// The pool is a **read** budget: every write goes through the single-writer
/// `WriteActor`, which owns its own connection. A small pool bounds per-thread
/// SQLite page caches and allocator growth, but only stays healthy if services
/// issue at most two concurrent pool queries per request.
#[derive(Debug, Clone)]
pub struct PoolConfig {
    pub max_connections: u32,
    /// `0` lets the pool shrink to nothing when idle.
    pub min_connections: u32,
    pub idle_timeout: Duration,
    pub acquire_timeout: Duration,
    pub slow_acquire_threshold: Duration,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self {
            max_connections: 4,
            min_connections: 1,
            idle_timeout: Duration::from_secs(90),
            acquire_timeout: Duration::from_secs(5),
            slow_acquire_threshold: Duration::from_millis(500),
        }
    }
}

impl PoolConfig {
    fn options(&self) -> SqlitePoolOptions {
        let max = self.max_connections.max(1);
        SqlitePoolOptions::new()
            .max_connections(max)
            .min_connections(self.min_connections.min(max))
            .idle_timeout(Some(self.idle_timeout))
            .acquire_timeout(self.acquire_timeout)
            .acquire_slow_threshold(self.slow_acquire_threshold)
    }
}

/// Open (or create) the database at `path` and apply all pending migrations.
/// Callers hold the returned pool for the lifetime of the application.
pub async fn init_pool(path: &Path) -> Result<SqlitePool, DbError> {
    init_pool_with(path, &PoolConfig::default()).await
}

pub async fn init_pool_with(path: &Path, config: &PoolConfig) -> Result<SqlitePool, DbError> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| DbError::PoolError(sqlx::Error::Io(e)))?;
    }

    let pool = config
        .options()
        .connect_with(sqlite_connect_options(path, true))
        .await?;

    assert_foreign_keys_enabled(&pool).await?;
    run_migrations(&pool).await?;

    Ok(pool)
}

/// Open (or create) the activity-feed database.
///
/// It lives in its own file (`events.db`) so the most frequent writer in the
/// system does not contend with the main database. Its schema is owned by the
/// embedded [`EVENTS_MIGRATOR`] ledger under `migrations/events/`; pre-ledger
/// files are refused rather than upgraded in place.
pub async fn init_event_pool(path: &Path) -> Result<SqlitePool, DbError> {
    init_event_pool_with(
        path,
        &PoolConfig {
            max_connections: 2,
            min_connections: 0,
            ..PoolConfig::default()
        },
    )
    .await
}

/// [`init_event_pool`] with an explicit [`PoolConfig`].
pub async fn init_event_pool_with(path: &Path, config: &PoolConfig) -> Result<SqlitePool, DbError> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| DbError::PoolError(sqlx::Error::Io(e)))?;
    }

    let pool = config
        .options()
        .connect_with(sqlite_connect_options(path, true))
        .await?;

    assert_foreign_keys_enabled(&pool).await?;

    // A pre-ledger events.db has activity_feed but no applied migration row.
    // Refuse it loudly instead of guessing at its schema or silently deleting it.
    if table_exists(&pool, "activity_feed").await? {
        let ledger_exists = table_exists(&pool, "_sqlx_migrations").await?;
        let applied: i64 = if ledger_exists {
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
                .fetch_one(&pool)
                .await?
        } else {
            0
        };
        if applied == 0 {
            return Err(DbError::LegacyEventsDatabase {
                path: path.display().to_string(),
            });
        }
    }

    EVENTS_MIGRATOR
        .run(&pool)
        .await
        .map_err(|e| DbError::MigrationError(e.into()))?;

    Ok(pool)
}

/// The 0.1.0-0.2.1 releases shipped the consolidated 18-migration baseline
/// with a comment pointing at the old schema snapshot path. The migration SQL
/// is semantically identical, but SQLx checksums the full file text, so those
/// databases would fail with `VersionMismatch`. Reconcile only that exact
/// comment-only difference; any other mismatch still fails startup below.
const LEGACY_BASELINE_SCHEMA_COMMENT: &str = "-- scripts/schema/0.1.0.schema.";
const CURRENT_BASELINE_SCHEMA_COMMENT: &str = "-- scripts/schema/applied.schema.";

async fn reconcile_legacy_baseline_checksums(pool: &SqlitePool) -> Result<(), DbError> {
    if !table_exists(pool, "_sqlx_migrations").await? {
        return Ok(());
    }
    let applied: Vec<(i64, Vec<u8>)> =
        sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations")
            .fetch_all(pool)
            .await?;
    for (version, checksum) in applied {
        let Some(migration) = MIGRATOR.iter().find(|m| m.version == version) else {
            continue;
        };
        if checksum.as_slice() == migration.checksum.as_ref() {
            continue;
        }
        let sql = migration.sql.as_str();
        if !sql.contains(CURRENT_BASELINE_SCHEMA_COMMENT) {
            continue;
        }
        let legacy_sql = sql.replace(
            CURRENT_BASELINE_SCHEMA_COMMENT,
            LEGACY_BASELINE_SCHEMA_COMMENT,
        );
        let legacy_checksum = sha2::Sha384::digest(legacy_sql.as_bytes());
        if checksum.as_slice() == legacy_checksum.as_slice() {
            sqlx::query("UPDATE _sqlx_migrations SET checksum = ?1 WHERE version = ?2")
                .bind(migration.checksum.as_ref())
                .bind(version)
                .execute(pool)
                .await?;
            warn!(
                version,
                "reconciled legacy 0.1.x baseline migration checksum (comment-only difference)"
            );
        }
    }
    Ok(())
}

/// Apply all pending migrations from the embedded migrator.
async fn run_migrations(pool: &SqlitePool) -> Result<(), DbError> {
    reconcile_legacy_baseline_checksums(pool).await?;
    match MIGRATOR.run(pool).await {
        // Reference data is materialized after the schema is current so fresh
        // and upgraded databases start with the same compiled genre catalog.
        // This runs during boot before the serial WriteActor is constructed.
        Ok(()) => crate::write_actor::sync_genre_catalog(pool)
            .await
            .map_err(DbError::GenreCatalogSync),
        Err(e) => {
            // A checksum mismatch means an already-applied migration was edited
            // in place, or the database predates the consolidated baseline. Do not
            // advise deleting user data: shipped migrations are immutable so real
            // installations upgrade forward; only pre-baseline dev databases are
            // recreated.
            if let sqlx::migrate::MigrateError::VersionMismatch(_) = &e {
                warn!(
                    "migration checksum mismatch — the database was created from a \
                     different migration history (an applied migration was edited, or \
                     this is a pre-baseline development database). Existing data was \
                     not modified; deploy a build whose migration matches the applied \
                     history or restore a compatible backup; only recreate a \
                     pre-baseline development database."
                );
            }
            Err(DbError::MigrationError(e.into()))
        }
    }
}

/// Run migrations against an ephemeral in-memory database for testing.
#[cfg(any(test, feature = "test-utils"))]
pub async fn init_test_pool() -> Result<SqlitePool, DbError> {
    // A `:memory:` database is per-connection: extra connections would each
    // open a separate empty schema, and nested queries would wait for a second
    // connection until the acquire timeout.
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlite_memory_options())
        .await?;

    assert_foreign_keys_enabled(&pool).await?;
    run_migrations(&pool).await?;

    Ok(pool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_config_defaults_to_four_and_clamps_to_one() {
        assert_eq!(
            PoolConfig::default().options().get_max_connections(),
            4,
            "the read pool defaults to the four-connection budget"
        );

        let zero = PoolConfig {
            max_connections: 0,
            min_connections: 9,
            ..PoolConfig::default()
        };
        assert_eq!(
            zero.options().get_max_connections(),
            1,
            "a zero/oversized config must still produce a usable pool"
        );
    }

    #[tokio::test]
    async fn migrations_apply_cleanly() {
        let pool = init_test_pool().await.expect("test pool");
        // Verify via a repository function rather than querying sqlite_master.
        let count = models::library::count(&pool)
            .await
            .expect("count libraries");
        assert_eq!(count, 0, "fresh database should have zero libraries");

        let shows = models::tv_show::find_by_library_id(&pool, LibraryId::new())
            .await
            .expect("tv_shows table exists and is queryable");
        assert!(shows.is_empty(), "no shows in fresh database");

        let artist = models::artist::find_by_name(&pool, "nonexistent")
            .await
            .expect("artists table exists and is queryable");
        assert!(artist.is_none(), "no artists in fresh database");

        let albums = models::album::find_by_artist_id(&pool, ArtistId::new())
            .await
            .expect("albums table exists and is queryable");
        assert!(albums.is_empty(), "no albums in fresh database");
    }

    #[tokio::test]
    async fn migrations_are_idempotent() {
        let pool = init_test_pool().await.expect("test pool");

        // Run migrations a second time — sqlx's migrator should be a no-op.
        MIGRATOR.run(&pool).await.expect("second migration run");

        let count = models::library::count(&pool)
            .await
            .expect("count libraries");
        assert_eq!(count, 0, "second run should not corrupt state");
    }

    fn shipped_migrations_dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations")
    }

    fn copy_previous_migrations(destination: &Path) -> (i64, Vec<(i64, std::path::PathBuf)>) {
        std::fs::create_dir_all(destination).expect("create previous migrations dir");
        let mut entries: Vec<(i64, std::path::PathBuf)> =
            std::fs::read_dir(shipped_migrations_dir())
                .expect("read shipped migrations")
                .map(|entry| entry.expect("migration entry").path())
                .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sql"))
                .map(|path| {
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .expect("utf-8 migration filename");
                    let version: i64 = name
                        .split('_')
                        .next()
                        .expect("migration version prefix")
                        .parse()
                        .expect("numeric migration version");
                    (version, path)
                })
                .collect();
        entries.sort_by_key(|(version, _)| *version);
        let latest_version = entries
            .last()
            .map(|(version, _)| *version)
            .expect("at least one shipped migration");
        // Seed the pre-upgrade database at the schema before the token-hashing
        // migration (and before any later migrations); the full migrator then
        // upgrades it through every newer migration.
        let baseline_version: i64 = 20_261_219_000_001;
        entries.retain(|(version, _)| *version < baseline_version);
        for (_, path) in &entries {
            let name = path.file_name().expect("migration filename");
            std::fs::copy(path, destination.join(name)).expect("copy previous migration");
        }
        (latest_version, entries)
    }

    #[tokio::test]
    async fn existing_database_upgrades_forward_and_preserves_data() {
        let dir = tempfile::tempdir().expect("temp dir");
        let previous_dir = dir.path().join("previous-migrations");
        let (latest_version, previous) = copy_previous_migrations(&previous_dir);
        assert!(
            !previous.is_empty(),
            "expected shipped migrations before the newest one"
        );

        let db_path = dir.path().join("upgrade.db");
        let pool = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&db_path)
                    .create_if_missing(true),
            )
            .await
            .expect("open upgrade database");

        let prior_migrator = sqlx::migrate::Migrator::new(previous_dir.as_path())
            .await
            .expect("load previous migration set");
        prior_migrator
            .run(&pool)
            .await
            .expect("apply previous release migrations");

        // Seed through the write actor, exactly as a previous release would.
        let (actor, handle) = crate::write_actor::WriteActor::new(&db_path)
            .await
            .expect("spawn write actor on pre-upgrade database");
        let actor_task = actor.spawn();
        let seeded =
            crate::test_support::seed_library(&handle, "Upgrade", crate::LibraryType::Movie, "")
                .await;
        let viewer = crate::test_support::seed_user(&handle, "viewer", false).await;
        let movie = crate::test_support::seed_media_item(&handle, &seeded.id, "/upgrade.mp4").await;
        // Use the previous release's columns: today's writer also sets
        // has_progress, which only exists after the lifetime migration.
        let finished =
            crate::test_support::seed_media_item(&handle, &seeded.id, "/finished.mp4").await;
        let legacy = async |item: &crate::ItemId, position: f64, completed: bool, plays: i64| {
            use crate::write_actor::{SqlValue, TableName, WritePriority};
            let id = crate::PlaybackStateId::new();
            handle
                .insert(
                    WritePriority::Low,
                    TableName::PlaybackState,
                    vec![
                        "id",
                        "user_id",
                        "media_item_id",
                        "position_seconds",
                        "duration_seconds",
                        "completed",
                        "play_count",
                        "created_at",
                        "updated_at",
                    ],
                    vec![
                        SqlValue::text(id.to_string()),
                        SqlValue::text(viewer.id.to_string()),
                        SqlValue::text(item.to_string()),
                        SqlValue::real(position),
                        SqlValue::real(100.0),
                        SqlValue::integer(i64::from(completed)),
                        SqlValue::integer(plays),
                        SqlValue::integer(1000),
                        SqlValue::integer(2000),
                    ],
                )
                .await
                .unwrap();
            sqlx::query_as::<_, models::playback_state::PlaybackState>(
                "SELECT * FROM playback_state WHERE id = ?",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        };
        let saved = legacy(&movie.id, 12.5, false, 3).await;
        let watched = legacy(&finished.id, 98.0, true, 2).await;
        handle.shutdown();
        let _ = actor_task.await;

        // Legacy plaintext token rows must be invalidated by the hashing
        // migration rather than surviving upgrade.
        sqlx::query(
            "insert into users (id, username, password_hash, created_at, updated_at) \
             values ('legacy-user', 'legacy', 'hash', 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("seed legacy user");
        sqlx::query(
            "insert into devices (id, user_id, token, first_seen_at, last_seen_at, created_at, updated_at) \
             values ('legacy-device', 'legacy-user', 'raw-device-token', 1, 1, 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("seed legacy device");
        sqlx::query(
            "insert into sessions (id, token, user_id, created_at, expires_at, last_seen_at) \
             values ('legacy-session', 'raw-session-token', 'legacy-user', 1, 9999999999, 1)",
        )
        .execute(&pool)
        .await
        .expect("seed legacy session");
        sqlx::query(
            "insert into share_tokens (token, scope_type, created_by, created_at) \
             values ('raw-share-token', 'server', 'legacy-user', 1)",
        )
        .execute(&pool)
        .await
        .expect("seed legacy share token");

        // Legacy genre vocabulary rows and provider bindings are reset by the
        // canonical-taxonomy migration rather than merged in place.
        sqlx::query(
            "insert into genres (id, name, created_at, updated_at) \
             values ('legacy-genre', 'Drama', 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("seed legacy genre");
        sqlx::query(
            "insert into provider_ids (id, entity_type, entity_id, provider, provider_key, created_at, updated_at) \
             values ('legacy-genre-pid', 'genre', 'legacy-genre', 'tmdb', '18', 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("seed legacy genre provider binding");

        // Exercise the real boot path (migrations followed by catalog sync).
        run_migrations(&pool)
            .await
            .expect("upgrade to current migrations and sync the catalog");

        let snapshot = models::playback_state::snapshot(&pool, &viewer.id, &movie.id)
            .await
            .expect("read migrated playback");
        assert_eq!(snapshot.state, Some(saved));
        assert_eq!(snapshot.revision, 1);
        assert!(snapshot.receipt.is_none());
        let other = models::playback_state::snapshot(&pool, &viewer.id, &finished.id)
            .await
            .unwrap();
        assert_eq!(other.state, Some(watched));
        assert_eq!(other.revision, 1);
        let stats = models::playback_state::admin_stats_for_user(&pool, viewer.id.clone())
            .await
            .unwrap();
        assert_eq!(stats.in_progress_items, 1);
        assert_eq!(stats.total_started_items, 2);
        assert_eq!(stats.totals.total_plays, 5);
        assert_eq!(stats.totals.total_completed_items, 2);
        assert_eq!(stats.totals.total_watched_seconds, 500);
        assert!(stats.totals.monthly.iter().all(|m| m.watched_seconds == 0));

        let legacy_genres: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM genres WHERE id = 'legacy-genre'")
                .fetch_one(&pool)
                .await
                .expect("count legacy genre after upgrade");
        assert_eq!(
            legacy_genres, 0,
            "legacy genre vocabulary is rebuilt cleanly by the taxonomy migration"
        );
        let synced_genres: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM genres")
            .fetch_one(&pool)
            .await
            .expect("count genres after upgrade");
        assert_eq!(
            synced_genres as usize,
            mariner_types::GENRE_CONCEPTS.len(),
            "boot path materializes the compiled catalog"
        );
        let legacy_genre_bindings: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM provider_ids WHERE entity_type = 'genre'")
                .fetch_one(&pool)
                .await
                .expect("count genre provider bindings after upgrade");
        assert_eq!(
            legacy_genre_bindings, 0,
            "legacy genre provider bindings are cleared by the taxonomy migration"
        );

        let legacy_sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions")
            .fetch_one(&pool)
            .await
            .expect("count legacy sessions");
        let legacy_devices: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices")
            .fetch_one(&pool)
            .await
            .expect("count legacy devices");
        let legacy_shares: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM share_tokens")
            .fetch_one(&pool)
            .await
            .expect("count legacy share tokens");
        assert_eq!(
            legacy_sessions, 0,
            "legacy plaintext sessions must be cleared"
        );
        assert_eq!(
            legacy_devices, 0,
            "legacy plaintext devices must be cleared"
        );
        assert_eq!(
            legacy_shares, 0,
            "legacy plaintext share rows must be cleared"
        );

        let applied_latest: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE version = ?")
                .bind(latest_version)
                .fetch_one(&pool)
                .await
                .expect("count applied latest migration");
        assert_eq!(applied_latest, 1, "newest migration must be applied");

        let preserved = models::library::find_by_id(&pool, seeded.id.clone())
            .await
            .expect("read pre-upgrade library after upgrade");
        assert_eq!(
            preserved.name, "Upgrade",
            "existing data must survive the upgrade"
        );

        let library_count = models::library::count(&pool)
            .await
            .expect("count libraries after upgrade");
        assert_eq!(library_count, 1, "pre-upgrade library row must survive");

        pool.close().await;
    }

    #[tokio::test]
    async fn editing_an_applied_migration_fails_with_version_mismatch() {
        let dir = tempfile::tempdir().expect("temp dir");
        let edited_dir = dir.path().join("edited-migrations");
        copy_previous_migrations(&edited_dir);

        // Build the complete migration set in the temp directory, then edit one
        // applied file so its checksum no longer matches the shipped set.
        let newest = std::fs::read_dir(shipped_migrations_dir())
            .expect("read shipped migrations")
            .map(|entry| entry.expect("migration entry").path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sql"))
            .max_by_key(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.split('_').next())
                    .and_then(|version| version.parse::<i64>().ok())
                    .unwrap_or(0)
            })
            .expect("newest shipped migration");
        std::fs::copy(
            &newest,
            edited_dir.join(newest.file_name().expect("filename")),
        )
        .expect("copy newest migration");

        let edited_file = std::fs::read_dir(&edited_dir)
            .expect("read edited migrations")
            .map(|entry| entry.expect("migration entry").path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sql"))
            .min_by_key(|path| path.file_name().map(std::ffi::OsString::from))
            .expect("at least one edited migration");
        let original_sql = std::fs::read_to_string(&edited_file).expect("read edited migration");
        std::fs::write(&edited_file, format!("{original_sql}\n-- local edit\n"))
            .expect("edit applied migration");

        let db_path = dir.path().join("edited.db");
        let pool = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&db_path)
                    .create_if_missing(true),
            )
            .await
            .expect("open edited database");

        let edited_migrator = sqlx::migrate::Migrator::new(edited_dir.as_path())
            .await
            .expect("load edited migration set");
        edited_migrator
            .run(&pool)
            .await
            .expect("apply edited migrations to create mismatched database");
        pool.close().await;

        let err = init_pool(&db_path)
            .await
            .expect_err("edited migration must fail startup");
        let DbError::MigrationError(source) = err else {
            panic!("expected MigrationError, got {err:?}");
        };
        let migrate_err = source
            .downcast_ref::<sqlx::migrate::MigrateError>()
            .expect("source should be a MigrateError");
        assert!(
            matches!(migrate_err, sqlx::migrate::MigrateError::VersionMismatch(_)),
            "expected VersionMismatch, got {migrate_err:?}"
        );
    }

    /// A migration that fails partway leaves the database at its previous
    /// schema with existing rows intact (sqlx rolls the transaction back) and
    /// the next boot with the shipped migrations still succeeds.
    #[tokio::test]
    async fn interrupted_migration_rolls_back_and_leaves_database_bootable() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db_path = dir.path().join("interrupted.db");
        let pool = init_pool(&db_path).await.expect("initial migrations");
        pool.close().await;
        let (actor, handle) = crate::write_actor::WriteActor::new(&db_path)
            .await
            .expect("spawn write actor on pre-upgrade database");
        let actor_task = actor.spawn();
        let seeded =
            crate::test_support::seed_library(&handle, "Survivor", crate::LibraryType::Movie, "")
                .await;
        let library_id = seeded.id.to_string();
        handle.shutdown();
        let _ = actor_task.await;

        let broken_dir = dir.path().join("interrupted-migrations");
        std::fs::create_dir_all(&broken_dir).expect("create broken migrations dir");
        for entry in std::fs::read_dir(shipped_migrations_dir()).expect("read shipped migrations") {
            let path = entry.expect("migration entry").path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("sql") {
                let name = path.file_name().expect("migration filename");
                std::fs::copy(&path, broken_dir.join(name)).expect("copy shipped migration");
            }
        }
        std::fs::write(
            broken_dir.join("29990101000001_interrupted_upgrade.sql"),
            concat!(
                "CREATE TABLE interrupted_probe (id TEXT PRIMARY KEY);\n",
                "INSERT",
                " INTO interrupted_probe (id) VALUES ('partial');\n",
                "INSERT",
                " INTO table_that_does_not_exist (id) VALUES ('boom');\n",
            ),
        )
        .expect("write failing migration");

        let broken_migrator = sqlx::migrate::Migrator::new(broken_dir.as_path())
            .await
            .expect("load broken migration set");
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(&db_path))
            .await
            .expect("reopen database");
        let err = broken_migrator
            .run(&pool)
            .await
            .expect_err("broken migration must fail");
        assert!(
            !matches!(err, sqlx::migrate::MigrateError::VersionMismatch(_)),
            "expected a migration failure, got VersionMismatch"
        );

        let survivor: String = sqlx::query_scalar("SELECT name FROM libraries WHERE id = ?1")
            .bind(&library_id)
            .fetch_one(&pool)
            .await
            .expect("previous data survives a failed migration");
        assert_eq!(survivor, "Survivor");
        let probe_tables: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'interrupted_probe'",
        )
        .fetch_one(&pool)
        .await
        .expect("inspect schema after failed migration");
        assert_eq!(probe_tables, 0, "partial migration statements roll back");
        pool.close().await;

        let pool = init_pool(&db_path)
            .await
            .expect("database boots with shipped migrations after interruption");
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM libraries WHERE id = ?1")
            .bind(&library_id)
            .fetch_one(&pool)
            .await
            .expect("row still present after retry");
        assert_eq!(count, 1);
        pool.close().await;
    }

    /// The legacy reconciliation only updates the exact known comment-only
    /// checksum; any other mismatch still fails startup with VersionMismatch.
    #[tokio::test]
    async fn non_legacy_checksum_mismatch_still_fails_with_version_mismatch() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db_path = dir.path().join("tampered.db");
        let pool = init_pool(&db_path).await.expect("initial migrations");
        pool.close().await;

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(&db_path))
            .await
            .expect("reopen database");
        sqlx::query("UPDATE _sqlx_migrations SET checksum = ?1 WHERE version = ?2")
            .bind(vec![0u8; 48])
            .bind(20_260_725_000_001_i64)
            .execute(&pool)
            .await
            .expect("corrupt one applied checksum");
        pool.close().await;

        let err = init_pool(&db_path)
            .await
            .expect_err("a non-legacy mismatch must still fail startup");
        let DbError::MigrationError(source) = err else {
            panic!("expected MigrationError, got {err:?}");
        };
        let migrate_err = source
            .downcast_ref::<sqlx::migrate::MigrateError>()
            .expect("source should be a MigrateError");
        assert!(
            matches!(migrate_err, sqlx::migrate::MigrateError::VersionMismatch(_)),
            "expected VersionMismatch, got {migrate_err:?}"
        );
    }

    #[tokio::test]
    async fn init_pool_creates_parent_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        let nested = dir.path().join("subdir").join("nested").join("test.db");

        // init_pool should create missing parent directories.
        let pool = init_pool(&nested)
            .await
            .expect("init_pool with nested path");

        assert!(nested.exists(), "database file should exist");
        assert!(
            nested.parent().unwrap().exists(),
            "parent directory should have been created"
        );

        // The pool works — query through a repository function.
        let count = models::library::count(&pool)
            .await
            .expect("count libraries");
        assert_eq!(count, 0);

        pool.close().await;
    }

    #[tokio::test]
    async fn init_pool_twice_is_idempotent() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db_path = dir.path().join("test.db");

        // First call: creates file + runs migrations.
        let pool1 = init_pool(&db_path).await.expect("first init_pool");
        pool1.close().await;

        // Second call against the same file: migrations are already applied.
        let pool2 = init_pool(&db_path).await.expect("second init_pool");

        let count = models::library::count(&pool2)
            .await
            .expect("count libraries");
        assert_eq!(count, 0, "re-init should not corrupt state");

        pool2.close().await;
    }

    #[tokio::test]
    async fn init_event_pool_creates_activity_feed_table() {
        let dir = tempfile::tempdir().expect("temp dir");
        let events_path = dir.path().join("events.db");

        let pool = init_event_pool(&events_path)
            .await
            .expect("init event pool");

        // The activity_feed table exists and is queryable via a repository function.
        let count = crate::models::activity_feed::count(&pool, None)
            .await
            .expect("activity_feed count");
        assert_eq!(count, 0, "fresh events DB should have zero feed entries");

        // Per-user scoping column exists on fresh files (regression guard: it must
        // not be reachable via a hand-written schema only).
        let user_id = crate::UserId::new();
        let scoped = crate::models::activity_feed::count(&pool, Some(&user_id))
            .await
            .expect("user-scoped activity_feed count");
        assert_eq!(
            scoped, 0,
            "fresh events DB should have zero per-user entries"
        );

        let applied: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(&pool)
            .await
            .expect("events migration ledger exists");
        assert_eq!(applied, 1, "baseline events migration is recorded");

        pool.close().await;
    }

    #[tokio::test]
    async fn init_event_pool_rejects_pre_ledger_events_databases() {
        for with_user_id in [false, true] {
            let dir = tempfile::tempdir().expect("temp dir");
            let events_path = dir.path().join("events.db");

            let old_pool = SqlitePoolOptions::new()
                .connect_with(
                    SqliteConnectOptions::new()
                        .filename(&events_path)
                        .create_if_missing(true),
                )
                .await
                .expect("old-schema events pool");
            let sql = if with_user_id {
                "CREATE TABLE activity_feed (
                    id          TEXT PRIMARY KEY NOT NULL,
                    event_name  TEXT NOT NULL,
                    event_data  TEXT NOT NULL,
                    created_at  INTEGER NOT NULL,
                    user_id     TEXT
                )"
            } else {
                "CREATE TABLE activity_feed (
                    id          TEXT PRIMARY KEY NOT NULL,
                    event_name  TEXT NOT NULL,
                    event_data  TEXT NOT NULL,
                    created_at  INTEGER NOT NULL
                )"
            };
            sqlx::query(sql)
                .execute(&old_pool)
                .await
                .expect("create pre-ledger activity_feed");
            old_pool.close().await;

            let err = init_event_pool(&events_path)
                .await
                .expect_err("pre-ledger events DB must be rejected");
            let DbError::LegacyEventsDatabase { path } = err else {
                panic!("expected LegacyEventsDatabase, got {err:?}");
            };
            assert_eq!(path, events_path.display().to_string());
        }
    }

    #[tokio::test]
    async fn init_event_pool_twice_is_idempotent() {
        let dir = tempfile::tempdir().expect("temp dir");
        let events_path = dir.path().join("events.db");

        let pool1 = init_event_pool(&events_path)
            .await
            .expect("first init_event_pool");
        pool1.close().await;

        let pool2 = init_event_pool(&events_path)
            .await
            .expect("second init_event_pool");
        let count = crate::models::activity_feed::count(&pool2, None)
            .await
            .expect("activity_feed count after reopen");
        assert_eq!(count, 0);
        pool2.close().await;
    }

    #[tokio::test]
    async fn connections_enforce_foreign_keys() {
        let memory = init_test_pool().await.expect("in-memory test pool");
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&memory)
            .await
            .expect("read in-memory pragma");
        assert_eq!(enabled, 1);
        memory.close().await;

        let dir = tempfile::tempdir().expect("temp dir");
        let main_path = dir.path().join("main.db");
        let main = init_pool(&main_path).await.expect("main pool");
        let mut main_conns = Vec::new();
        for _ in 0..4 {
            main_conns.push(main.acquire().await.expect("main connection"));
        }
        for conn in &mut main_conns {
            let value: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
                .fetch_one(&mut **conn)
                .await
                .expect("read main pragma");
            assert_eq!(value, 1, "every main pool connection must enforce FKs");
        }
        drop(main_conns);
        main.close().await;

        let events_path = dir.path().join("events.db");
        let events = init_event_pool(&events_path).await.expect("events pool");
        let mut event_conns = Vec::new();
        for _ in 0..2 {
            event_conns.push(events.acquire().await.expect("events connection"));
        }
        for conn in &mut event_conns {
            let value: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
                .fetch_one(&mut **conn)
                .await
                .expect("read events pragma");
            assert_eq!(value, 1, "every events pool connection must enforce FKs");
        }
        drop(event_conns);
        events.close().await;
    }

    #[tokio::test]
    async fn disabled_foreign_keys_fails_the_boot_assertion() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(":memory:")
                    .in_memory(true)
                    .pragma("foreign_keys", "OFF"),
            )
            .await
            .expect("open pool with foreign keys disabled");
        let err = assert_foreign_keys_enabled(&pool)
            .await
            .expect_err("boot assertion must reject disabled FKs");
        assert!(matches!(err, DbError::ForeignKeysDisabled));
        pool.close().await;
    }

    // Cross-table integration test: four tables, validating the "no silent
    // overwrite" contract.
    #[tokio::test]
    async fn metadata_override_does_not_destroy_provider_values() {
        let db = crate::test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();

        let lib =
            crate::test_support::seed_library(&handle, "Movies", models::LibraryType::Movie, "")
                .await;

        let item = crate::test_support::seed_media_item(&handle, &lib.id, "/movies/test.mkv").await;

        let _meta =
            crate::test_support::seed_media_metadata(&handle, &item.id, "Original Title").await;

        let _override =
            crate::test_support::seed_metadata_override(&handle, &item.id, "title", "Edited Title")
                .await;

        let meta = models::media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("query original metadata");

        assert_eq!(meta.title, "Original Title");

        let overrides = models::metadata_override::find_by_media_item_id(&pool, item.id)
            .await
            .expect("query overrides");

        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides[0].field_name, "title");
        assert_eq!(overrides[0].override_value, "Edited Title");
    }

    // Full 4-table chain: libraries → tv_shows → tv_seasons → media_items, plus
    // the FK RESTRICT that stops a show being deleted while seasons exist.
    #[tokio::test]
    async fn tv_hierarchy_chain_round_trips() {
        let db = crate::test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();

        let lib =
            crate::test_support::seed_library(&handle, "TV Shows", models::LibraryType::Tv, "")
                .await;

        let show = crate::test_support::seed_tv_show(&handle, &lib.id, "Test Show", None).await;
        assert_eq!(show.library_id, lib.id.clone());

        let s1 = crate::test_support::seed_tv_season(&handle, &show.id, 1).await;
        let s2 = crate::test_support::seed_tv_season(&handle, &show.id, 2).await;

        // seed_media_item doesn't support season/episode; update after insert.
        let ep1 =
            crate::test_support::seed_media_item(&handle, &lib.id, "/tv/test_show/s01e01.mkv")
                .await;
        crate::test_support::link_item_to_season(
            &handle,
            &pool,
            &crate::models::LinkToSeasonParams {
                id: ep1.id.clone(),
                season_id: s1.id.clone(),
                episode_number: 1,
            },
        )
        .await
        .expect("update ep1 season/episode");

        let ep2 =
            crate::test_support::seed_media_item(&handle, &lib.id, "/tv/test_show/s02e01.mkv")
                .await;
        crate::test_support::link_item_to_season(
            &handle,
            &pool,
            &crate::models::LinkToSeasonParams {
                id: ep2.id.clone(),
                season_id: s2.id.clone(),
                episode_number: 1,
            },
        )
        .await
        .expect("update ep2 season/episode");

        let show_eps = models::media_item::find_by_show_id(&pool, show.id.clone())
            .await
            .expect("find_by_show_id");

        assert_eq!(show_eps.len(), 2, "should find both episodes");
        // Ordered by season_number, then episode_number: s01e01, s02e01.
        assert_eq!(show_eps[0].season_id, Some(s1.id.clone()));
        assert_eq!(show_eps[0].episode_number, Some(1));
        assert_eq!(show_eps[1].season_id, Some(s2.id.clone()));
        assert_eq!(show_eps[1].episode_number, Some(1));

        let seasons = models::tv_season::find_by_show_id(&pool, show.id.clone())
            .await
            .expect("find_by_show_id");
        assert_eq!(seasons.len(), 2);
        assert_eq!(seasons[0].season_number, 1);
        assert_eq!(seasons[1].season_number, 2);

        // Verify RESTRICT: the show cannot be deleted while seasons still exist.
        let err = models::tv_show::delete(&handle, show.id)
            .await
            .expect_err("delete show should fail");
        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("foreign") || msg.contains("constraint"),
            "expected FK constraint, got: {err}"
        );
    }
}
