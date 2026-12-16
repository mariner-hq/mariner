//! Database lifecycle: pool creation, migration application.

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

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum DbError {
    #[error("failed to create database pool: {0}")]
    PoolError(#[from] sqlx::Error),

    #[error("migration failed: {0}")]
    MigrationError(#[source] Box<dyn std::error::Error + Send + Sync>),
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
        .connect_with(
            SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .pragma("journal_mode", "WAL")
                .pragma("synchronous", "NORMAL")
                .pragma("busy_timeout", "5000")
                .busy_timeout(Duration::from_secs(5)),
        )
        .await?;

    run_migrations(&pool).await?;

    Ok(pool)
}

/// Open (or create) the activity-feed database.
///
/// It lives in its own file (`events.db`) so the most frequent writer in the
/// system does not contend with the main database, and no sqlx migration ever
/// runs against it — this function is the schema source of truth and must be
/// idempotent. New `activity_feed` columns therefore belong in BOTH the
/// `CREATE TABLE` and the guarded `ALTER TABLE` below, or existing files 500
/// with "no such column".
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
        .connect_with(
            SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .pragma("journal_mode", "WAL")
                .pragma("synchronous", "NORMAL")
                .pragma("busy_timeout", "5000")
                .busy_timeout(Duration::from_secs(5)),
        )
        .await?;

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS activity_feed (
            id          TEXT PRIMARY KEY NOT NULL,
            event_name  TEXT NOT NULL,
            event_data  TEXT NOT NULL,
            created_at  INTEGER NOT NULL,
            user_id     TEXT
        )",
    )
    .execute(&pool)
    .await
    .map_err(DbError::PoolError)?;

    // Pre-existing events.db files predate per-user scoping and lack `user_id`;
    // SQLite has no `ADD COLUMN IF NOT EXISTS`, so upgrade conditionally.
    let user_id_exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('activity_feed') WHERE name = 'user_id'",
    )
    .fetch_one(&pool)
    .await
    .map_err(DbError::PoolError)?;
    if user_id_exists == 0 {
        sqlx::query("ALTER TABLE activity_feed ADD COLUMN user_id TEXT")
            .execute(&pool)
            .await
            .map_err(DbError::PoolError)?;
    }

    // The migration declares this index but never runs here; without it the
    // hourly prune and the newest-first list full-scan.
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_activity_feed_created_at ON activity_feed(created_at)",
    )
    .execute(&pool)
    .await
    .map_err(DbError::PoolError)?;

    Ok(pool)
}

/// Apply all pending migrations from the embedded migrator.
async fn run_migrations(pool: &SqlitePool) -> Result<(), DbError> {
    match MIGRATOR.run(pool).await {
        Ok(()) => Ok(()),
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
    let pool = SqlitePoolOptions::new().connect(":memory:").await?;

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
        let (latest_version, _) = entries.pop().expect("at least one shipped migration");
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
        handle.shutdown();
        let _ = actor_task.await;

        MIGRATOR
            .run(&pool)
            .await
            .expect("upgrade to current migrations");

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
        // not be reachable via migration only, which never runs here).
        let user_id = crate::UserId::new();
        let scoped = crate::models::activity_feed::count(&pool, Some(&user_id))
            .await
            .expect("user-scoped activity_feed count");
        assert_eq!(
            scoped, 0,
            "fresh events DB should have zero per-user entries"
        );

        pool.close().await;
    }

    #[tokio::test]
    async fn init_event_pool_upgrades_existing_events_db_without_user_id() {
        let dir = tempfile::tempdir().expect("temp dir");
        let events_path = dir.path().join("events.db");

        // Simulate an events.db created before per-user scoping (no user_id).
        let old_pool = SqlitePoolOptions::new()
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&events_path)
                    .create_if_missing(true),
            )
            .await
            .expect("old-schema events pool");
        sqlx::query(
            "CREATE TABLE activity_feed (
                id          TEXT PRIMARY KEY NOT NULL,
                event_name  TEXT NOT NULL,
                event_data  TEXT NOT NULL,
                created_at  INTEGER NOT NULL
            )",
        )
        .execute(&old_pool)
        .await
        .expect("create pre-user_id activity_feed");
        old_pool.close().await;

        // init_event_pool must upgrade the file in place, not just create fresh.
        let pool = init_event_pool(&events_path)
            .await
            .expect("init event pool");
        let user_id = crate::UserId::new();
        let scoped = crate::models::activity_feed::count(&pool, Some(&user_id))
            .await
            .expect("user-scoped activity_feed count after upgrade");
        assert_eq!(scoped, 0, "upgraded events DB supports user-scoped queries");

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
