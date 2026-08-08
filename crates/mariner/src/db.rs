//! Database lifecycle: pool creation, migration application.
//!
//! On startup the binary calls `init_pool` with the path from `Config`,
//! which opens/creates the SQLite file and applies pending migrations.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::path::Path;
use thiserror::Error;
use tracing::warn;

#[cfg(test)]
use mariner_core::domain::{ArtistId, LibraryId};
#[cfg(test)]
use mariner_core::models;

/// Migrations embedded into the binary at compile time via `sqlx::migrate!()`.
/// Path is relative to the crate root (crates/mariner/), traversing up two
/// levels to the workspace root's `migrations/` directory.
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Errors that can occur during database initialization.
#[derive(Error, Debug)]
pub enum DbError {
    /// The pool could not be created (filesystem issue, bad path, etc.).
    #[error("failed to create database pool: {0}")]
    PoolError(#[from] sqlx::Error),

    /// One or more migrations failed to apply.
    #[error("migration failed: {0}")]
    MigrationError(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// Open (or create) the SQLite database at `path` and apply all pending
/// migrations from the `migrations/` directory.
///
/// The returned pool is ready for querying — callers should hold it for
/// the lifetime of the application (or pass it via Axum state).
pub async fn init_pool(path: &Path) -> Result<SqlitePool, DbError> {
    // Ensure parent directory exists.
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| DbError::PoolError(sqlx::Error::Io(e)))?;
    }

    let pool = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .pragma("journal_mode", "WAL")
                .pragma("synchronous", "NORMAL"),
        )
        .await?;

    run_migrations(&pool).await?;

    Ok(pool)
}

/// Apply all pending migrations from the embedded migrator.
async fn run_migrations(pool: &SqlitePool) -> Result<(), DbError> {
    match MIGRATOR.run(pool).await {
        Ok(()) => Ok(()),
        Err(e) => {
            // Detect checksum mismatch from rewrites-in-place (MAR-UUID/ADR-030).
            // Pre-alpha — no deployed DBs, so the guidance is to delete & recreate.
            if let sqlx::migrate::MigrateError::VersionMismatch(_) = &e {
                warn!(
                    "migration checksum mismatch — the schema was rewritten in place \
                     (MAR-UUID). Delete the database file and restart to recreate."
                );
            }
            Err(DbError::MigrationError(e.into()))
        }
    }
}

/// Run migrations against an ephemeral in-memory database for testing.
#[cfg(test)]
pub async fn init_test_pool() -> Result<SqlitePool, DbError> {
    let pool = SqlitePoolOptions::new().connect(":memory:").await?;

    run_migrations(&pool).await?;

    Ok(pool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrations_apply_cleanly() {
        let pool = init_test_pool().await.expect("test pool");
        // Use a repository function to verify the schema is usable
        // (honours ADR-014 instead of querying sqlite_master).
        let count = models::library::count(&pool)
            .await
            .expect("count libraries");
        assert_eq!(count, 0, "fresh database should have zero libraries");

        // Verify MAR-017 tables were created and are queryable.
        let shows = models::tv_show::find_by_library_id(&pool, LibraryId::new())
            .await
            .expect("tv_shows table exists and is queryable");
        assert!(shows.is_empty(), "no shows in fresh database");

        // Verify MAR-018 tables were created and are queryable.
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

        // Tables still work after second run.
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

    // ── Cross-table integration test ──────────────────────────────────────────
    //
    // This test spans four tables (libraries, media_items, media_metadata,
    // metadata_overrides) and validates the "no silent overwrite" contract.
    // It lives here (the binary crate, not core's models/) as an explicit
    // exception to both "tests in model files" and "db.rs lifecycle-only".
    #[tokio::test]
    async fn metadata_override_does_not_destroy_provider_values() {
        let pool = init_test_pool().await.expect("test pool");

        fn now() -> i64 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64
        }

        let t = now();

        // Set up: library + media item.
        let lib = models::library::insert(
            &pool,
            &models::NewLibrary {
                name: "Movies".to_owned(),
                r#type: models::LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let item = models::media_item::insert(
            &pool,
            &models::NewMediaItem::builder()
                .library_id(lib.id)
                .path("/movies/test.mkv".to_owned())
                .size(1_000_000_000)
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
        .expect("insert media item");

        // Insert provider metadata.
        let _meta = models::media_metadata::insert(
            &pool,
            &models::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Original Title".to_owned())
                .year(Some(2020))
                .runtime(Some(7200))
                .overview(Some("Original overview".to_owned()))
                .poster_url(Some("https://example.com/poster.jpg".to_owned()))
                .provider(Some("tmdb".to_owned()))
                .provider_id(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert metadata");

        // Apply a manual override for the title.
        let _override = models::metadata_override::insert(
            &pool,
            &models::NewMetadataOverride {
                media_item_id: item.id.clone(),
                field_name: "title".to_owned(),
                override_value: "Edited Title".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert override");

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

    // ── TV hierarchy integration test (MAR-017) ────────────────────────────────
    //
    // Validates the full 4-table chain: libraries → tv_shows → tv_seasons →
    // media_items (with season_id/episode_number populated). Catches regressions
    // where a migration breaks the FK graph or a future task drops the partial
    // unique index.
    #[tokio::test]
    async fn tv_hierarchy_chain_round_trips() {
        let pool = init_test_pool().await.expect("test pool");

        fn now() -> i64 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64
        }

        let t = now();

        // Step 1: create a TV library.
        let lib = models::library::insert(
            &pool,
            &models::NewLibrary {
                name: "TV Shows".to_owned(),
                r#type: models::LibraryType::Tv,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert TV library");

        // Step 2: create a show in that library.
        let show = models::tv_show::insert(
            &pool,
            &models::NewTvShow {
                library_id: lib.id.clone(),
                title: "Test Show".to_owned(),
                provider_id: Some("tmdb-tv-42".to_owned()),
                provider: Some("tmdb".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        assert_eq!(show.library_id, lib.id.clone());

        // Step 3: create two seasons under the show.
        let s1 = models::tv_season::insert(
            &pool,
            &models::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season 1");

        let s2 = models::tv_season::insert(
            &pool,
            &models::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 2,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season 2");

        // Step 4: insert episodes linked to each season.
        let _ep1 = models::media_item::insert(
            &pool,
            &models::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/tv/test_show/s01e01.mkv".to_owned())
                .size(500_000_000)
                .mtime(t)
                .season_id(Some(s1.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert s01e01");

        let _ep2 = models::media_item::insert(
            &pool,
            &models::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/tv/test_show/s02e01.mkv".to_owned())
                .size(500_000_000)
                .mtime(t)
                .season_id(Some(s2.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert s02e01");

        // Step 5: query episodes by show (crosses seasons, ordered).
        let show_eps = models::media_item::find_by_show_id(&pool, show.id.clone())
            .await
            .expect("find_by_show_id");

        assert_eq!(show_eps.len(), 2, "should find both episodes");
        // Ordered by season_number, then episode_number: s01e01, s02e01.
        assert_eq!(show_eps[0].season_id, Some(s1.id.clone()));
        assert_eq!(show_eps[0].episode_number, Some(1));
        assert_eq!(show_eps[1].season_id, Some(s2.id.clone()));
        assert_eq!(show_eps[1].episode_number, Some(1));

        // Step 6: verify seasons are queryable under the show.
        let seasons = models::tv_season::find_by_show_id(&pool, show.id.clone())
            .await
            .expect("find_by_show_id");
        assert_eq!(seasons.len(), 2);
        assert_eq!(seasons[0].season_number, 1);
        assert_eq!(seasons[1].season_number, 2);

        // Step 7: verify RESTRICT — cannot delete show while seasons exist.
        let err = models::tv_show::delete(&pool, show.id)
            .await
            .expect_err("delete show should fail");
        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("foreign") || msg.contains("constraint"),
            "expected FK constraint, got: {err}"
        );
    }
}
