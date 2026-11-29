//! Database lifecycle: pool creation, migration application.
//!
//! On startup the binary calls `init_pool` with the path from `Config`,
//! which opens/creates the SQLite file and applies pending migrations.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::path::Path;
use std::time::Duration;
use thiserror::Error;
use tracing::warn;

#[cfg(test)]
use crate::{models, ArtistId, LibraryId};

/// Migrations embedded at compile time. The path is relative to the crate
/// root (`crates/mariner/`), so `../../migrations` reaches the workspace-root
/// `migrations/` directory.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Errors that can occur during database initialization.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum DbError {
    /// The pool could not be created (filesystem issue, bad path, etc.).
    #[error("failed to create database pool: {0}")]
    PoolError(#[from] sqlx::Error),

    /// One or more migrations failed to apply.
    #[error("migration failed: {0}")]
    MigrationError(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// Connection-pool sizing and timeout policy.
///
/// The pool is a **read** budget: every write goes through the single-writer
/// `WriteActor`, which owns its own connection. A small pool bounds per-thread
/// SQLite page caches and glibc allocator arena growth, but it only stays
/// healthy if request-level read fan-out respects it — services must never
/// issue more than two concurrent pool queries per request.
#[derive(Debug, Clone)]
pub struct PoolConfig {
    /// Upper bound on simultaneously checked-out read connections.
    pub max_connections: u32,
    /// Connections kept warm. `0` lets the pool shrink to nothing when idle.
    pub min_connections: u32,
    /// How long an idle connection is kept before it is closed.
    pub idle_timeout: Duration,
    /// How long a caller waits for a connection before failing.
    pub acquire_timeout: Duration,
    /// Log a warning when an acquire takes longer than this.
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

/// Open (or create) the SQLite database at `path` and apply all pending
/// migrations from the `migrations/` directory.
///
/// The returned pool is ready for querying — callers should hold it for
/// the lifetime of the application (or pass it via Axum state).
pub async fn init_pool(path: &Path) -> Result<SqlitePool, DbError> {
    init_pool_with(path, &PoolConfig::default()).await
}

/// [`init_pool`] with an explicit [`PoolConfig`].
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

/// Open (or create) the activity-feed / events SQLite database.
///
/// This is a standalone database with no migrations — `init_event_pool` is
/// the schema source of truth for its single `activity_feed` table and runs
/// idempotently: it creates the table on fresh files and upgrades
/// pre-existing files in place. It lives in its own file (`events.db`) so
/// the most frequent writer in the system does not contend with the main
/// database.
///
/// New `activity_feed` columns MUST be added here — in the `CREATE TABLE`
/// (fresh files) AND in the guarded `ALTER TABLE` below (pre-existing
/// files). sqlx migrations never run against this database, so a migration
/// alone is not enough (regression 2026-08-17: `user_id` was added by
/// migration only and existing `events.db` files 500'd with
/// "no such column: user_id").
///
/// See `docs/plans/write-actor.md` §7 for rationale.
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

    // Pre-existing events.db files predate per-user feed scoping and lack
    // `user_id`; `CREATE TABLE IF NOT EXISTS` is a no-op for them and SQLite
    // has no `ADD COLUMN IF NOT EXISTS` — upgrade conditionally.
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

    // The migration declares this index but never runs against events.db;
    // without it the hourly prune and the newest-first list full-scan.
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
            // A checksum mismatch means the schema was rewritten in place; pre-alpha
            // has no deployed databases, so the fix is to delete and recreate.
            if let sqlx::migrate::MigrateError::VersionMismatch(_) = &e {
                warn!(
                    "migration checksum mismatch — the schema was rewritten in place. \
                     Delete the database file and restart to recreate."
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

        // Verify TV-show tables were created and are queryable.
        let shows = models::tv_show::find_by_library_id(&pool, LibraryId::new())
            .await
            .expect("tv_shows table exists and is queryable");
        assert!(shows.is_empty(), "no shows in fresh database");

        // Verify artist/album tables were created and are queryable.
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

        // Second call against the same file: should succeed (migrations already applied).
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

        // Per-user scoping column exists on fresh files (regression guard:
        // `user_id` was once added by migration only, which never runs
        // against events.db).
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

    // ── Cross-table integration test ──────────────────────────────────────────
    //
    // This test spans four tables (libraries, media_items, media_metadata,
    // metadata_overrides) and validates the "no silent overwrite" contract.
    // It lives here (the binary crate, not core's models/) as an explicit
    // exception to both "tests in model files" and "db.rs lifecycle-only".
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

        // Verify the original provider value is still intact.
        let meta = models::media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("query original metadata");

        assert_eq!(meta.title, "Original Title");

        // Verify the override exists.
        let overrides = models::metadata_override::find_by_media_item_id(&pool, item.id)
            .await
            .expect("query overrides");

        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides[0].field_name, "title");
        assert_eq!(overrides[0].override_value, "Edited Title");
    }

    // ── TV hierarchy integration test ─────────────────────────────────────────
    //
    // Validates the full 4-table chain: libraries → tv_shows → tv_seasons →
    // media_items (with season_id/episode_number populated). Catches regressions
    // where a migration breaks the FK graph or a future task drops the partial
    // unique index.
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
