//! Cross-version upgrade fixture gate.
//!
//! Opens a copy of each checked-in synthetic release fixture with the current
//! embedded migrator, verifies migrations finish, key rows survive, the DB is
//! structurally valid, and its schema matches a fresh current database.
//!
//! These tests are `#[ignore]`d so the regular workspace suite does not run
//! them on every Rust PR. The scoped migration gate runs them explicitly:
//!   bash scripts/verify/migration-upgrade.sh

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use mariner_db::{MIGRATOR, init_pool};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
struct Manifest {
    schema_version: u32,
    fixtures: Vec<FixtureEntry>,
}

#[derive(Debug, Deserialize)]
struct FixtureEntry {
    file: String,
    tags: Vec<String>,
    migration_count: usize,
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/upgrade")
}

fn load_manifest() -> Manifest {
    let path = fixtures_dir().join("manifest.json");
    let raw = std::fs::read_to_string(&path).expect("read fixture manifest");
    let manifest: Manifest = serde_json::from_str(&raw).expect("parse fixture manifest");
    assert_eq!(manifest.schema_version, 1, "manifest schema version");
    assert!(!manifest.fixtures.is_empty(), "manifest must list fixtures");
    manifest
}

async fn schema_of(pool: &sqlx::SqlitePool) -> Vec<(String, String, String, Option<String>)> {
    sqlx::query_as(
        "SELECT type, name, tbl_name, sql FROM sqlite_master \
         WHERE name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations' \
         ORDER BY type, name",
    )
    .fetch_all(pool)
    .await
    .expect("read sqlite_master")
}

async fn assert_key_rows_survive(pool: &sqlx::SqlitePool, fixture_file: &str) {
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await
        .expect("count users");
    assert_eq!(users, 2, "{fixture_file}: users survive");

    let admin: String =
        sqlx::query_scalar("SELECT display_name FROM users WHERE username = 'synthetic-admin'")
            .fetch_one(pool)
            .await
            .expect("read synthetic admin");
    assert_eq!(
        admin, "Synthetic Admin",
        "{fixture_file}: user row unchanged"
    );

    let libraries: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM libraries")
        .fetch_one(pool)
        .await
        .expect("count libraries");
    assert_eq!(libraries, 2, "{fixture_file}: libraries survive");

    let media_items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_items")
        .fetch_one(pool)
        .await
        .expect("count media items");
    assert_eq!(media_items, 2, "{fixture_file}: media items survive");

    let title: String = sqlx::query_scalar(
        "SELECT title FROM media_metadata WHERE id = '11111111-1111-7111-8111-000000000501'",
    )
    .fetch_one(pool)
    .await
    .expect("read metadata title");
    assert_eq!(
        title, "Synthetic Movie",
        "{fixture_file}: metadata survives"
    );

    let position: f64 = sqlx::query_scalar(
        "SELECT position_seconds FROM playback_state \
         WHERE id = '11111111-1111-7111-8111-000000001101'",
    )
    .fetch_one(pool)
    .await
    .expect("read playback state");
    assert_eq!(position, 42.5, "{fixture_file}: playback state survives");
    let history: (i64, f64) = sqlx::query_as(
        "SELECT play_count, watched_seconds FROM playback_lifetime \
         WHERE user_id = '11111111-1111-7111-8111-000000000102' \
           AND media_item_id = '11111111-1111-7111-8111-000000000301'",
    )
    .fetch_one(pool)
    .await
    .expect("an unfinished rewatch retains earlier plays");
    assert_eq!(history, (1, 7200.0), "{fixture_file}: lifetime credit");

    let favorites: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user_favorites")
        .fetch_one(pool)
        .await
        .expect("count favorites");
    assert_eq!(favorites, 1, "{fixture_file}: favorites survive");

    let subtitles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subtitles")
        .fetch_one(pool)
        .await
        .expect("count subtitles");
    assert_eq!(subtitles, 1, "{fixture_file}: subtitles survive");

    let markers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_markers")
        .fetch_one(pool)
        .await
        .expect("count markers");
    assert_eq!(markers, 2, "{fixture_file}: markers survive");

    let trickplay: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trickplay_data")
        .fetch_one(pool)
        .await
        .expect("count trickplay");
    assert_eq!(trickplay, 1, "{fixture_file}: trickplay survives");

    let setting: String = sqlx::query_scalar(
        "SELECT value FROM app_settings WHERE key = 'auth.session_expiry_hours'",
    )
    .fetch_one(pool)
    .await
    .expect("read setting");
    assert_eq!(setting, "24", "{fixture_file}: settings survive");
}

async fn assert_database_valid(pool: &sqlx::SqlitePool, fixture_file: &str) {
    mariner_db::maintenance::quick_check(pool)
        .await
        .expect("restored/upgraded database passes quick_check");
    let fk_violations = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(pool)
        .await
        .expect("run foreign_key_check");
    assert!(
        fk_violations.is_empty(),
        "{fixture_file}: foreign_key_check must be empty"
    );
    let applied: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
        .fetch_one(pool)
        .await
        .expect("count applied migrations");
    let expected = MIGRATOR.iter().count() as i64;
    assert_eq!(
        applied, expected,
        "{fixture_file}: all current migrations applied"
    );
}

#[tokio::test]
#[ignore = "run by scripts/verify/migration-upgrade.sh (scoped migration gate)"]
async fn released_fixtures_upgrade_with_current_migrator() {
    let manifest = load_manifest();
    let fresh_dir = tempfile::tempdir().expect("temp dir for fresh DB");
    let fresh_path = fresh_dir.path().join("fresh.db");
    let fresh_pool = init_pool(&fresh_path).await.expect("fresh current DB");
    let fresh_schema = schema_of(&fresh_pool).await;
    fresh_pool.close().await;

    for fixture in &manifest.fixtures {
        let source = fixtures_dir().join(&fixture.file);
        assert!(source.is_file(), "fixture file exists: {}", fixture.file);
        let dir = tempfile::tempdir().expect("temp dir for fixture copy");
        let copy = dir.path().join(&fixture.file);
        std::fs::copy(&source, &copy).expect("copy fixture");

        let pre_migrations: i64 = {
            let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", copy.display()))
                .await
                .expect("open fixture read-only check");
            let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
                .fetch_one(&pool)
                .await
                .expect("fixture migration count");
            pool.close().await;
            count
        };
        assert_eq!(
            pre_migrations as usize,
            fixture.migration_count,
            "{}: fixture provenance migration count (tags: {})",
            fixture.file,
            fixture.tags.join(", ")
        );

        let pool = init_pool(&copy)
            .await
            .unwrap_or_else(|e| panic!("{} failed to upgrade: {e}", fixture.file));
        assert_key_rows_survive(&pool, &fixture.file).await;
        assert_database_valid(&pool, &fixture.file).await;
        assert_eq!(
            schema_of(&pool).await,
            fresh_schema,
            "{}: upgraded schema matches a fresh current database (tags: {})",
            fixture.file,
            fixture.tags.join(", ")
        );
        pool.close().await;
        println!(
            "OK - {} upgraded from tags {}",
            fixture.file,
            fixture.tags.join(", ")
        );
    }
}
