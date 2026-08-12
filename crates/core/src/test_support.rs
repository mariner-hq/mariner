//! Shared test helpers for model repository tests.
//!
//! Provides an in-memory SQLite pool with migrations applied,
//! so each model-file test module can get a ready-to-use pool
//! without duplicating the setup boilerplate.
//!
//! # Entity factories (MAR-101 follow-up)
//!
//! Every test that needs a library, media item, or other domain entity should
//! use the factory functions below instead of constructing `NewLibrary` /
//! `NewMediaItem` / ... by hand. When a schema field is added, only the
//! factory changes — no test call site needs updating.

use std::path::{Path, PathBuf};

use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// Pool helpers
// ---------------------------------------------------------------------------

/// Create an in-memory SQLite database with all migrations applied.
///
/// For tests that don't yet use the WriteActor. When the test's service is
/// migrated to the actor, switch to [`test_db`].
pub async fn test_pool() -> SqlitePool {
    let pool = SqlitePool::connect(":memory:")
        .await
        .expect("failed to create in-memory SQLite pool");

    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .expect("failed to run migrations on test pool");

    pool
}

// ---------------------------------------------------------------------------
// TestDb — canonical actor-aware test database
// ---------------------------------------------------------------------------

/// A test database that owns a file-backed pool, a spawned WriteActor on the
/// same file, and the [`TempDir`] that keeps everything alive.
///
/// `TestDb` is dropped at the end of the test — the directory, pool, and
/// actor are all cleaned up automatically.
///
/// `SqlitePool` is `Arc`-backed — `db.pool.clone()` is cheap.
#[cfg(any(test, feature = "test-utils"))]
pub struct TestDb {
    pub pool: SqlitePool,
    pub handle: crate::write_actor::WriteActorHandle,
    _dir: tempfile::TempDir,
}

/// Canonical actor-aware test database: file-backed pool + WriteActor on the
/// **same** database, migrations applied, actor spawned.
///
/// Every test of an actor-backed service calls this. For tests of services
/// not yet migrated, use [`test_pool`] and switch to `test_db` on migration.
///
/// ```ignore
/// let db = test_support::test_db().await;
/// let pool = db.pool.clone(); // cheap Arc clone
/// // db.handle for the WriteActor
/// ```
#[cfg(any(test, feature = "test-utils"))]
pub async fn test_db() -> TestDb {
    let dir = tempfile::tempdir().expect("temp dir for test database");
    let db_path = dir.path().join("test.db");

    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&db_path)
                .create_if_missing(true)
                .pragma("journal_mode", "WAL")
                .pragma("synchronous", "NORMAL")
                .busy_timeout(std::time::Duration::from_secs(5)),
        )
        .await
        .expect("failed to create file-backed SQLite pool");

    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .expect("failed to run migrations on test database");

    let (actor, handle) = crate::write_actor::WriteActor::new(&db_path)
        .await
        .expect("WriteActor");
    actor.spawn();

    TestDb {
        pool,
        handle,
        _dir: dir,
    }
}

/// File-backed pool without an actor — only for tests that need the
/// `TempDir` and pool separately (currently just `scan.rs`).
/// Prefer [`test_db`] for new tests.
#[doc(hidden)]
pub async fn test_pool_file() -> (SqlitePool, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir for file-backed test db");
    let db_path = dir.path().join("test.db");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(db_path)
                .create_if_missing(true)
                .pragma("journal_mode", "WAL"),
        )
        .await
        .expect("failed to create file-backed SQLite pool");

    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .expect("failed to run migrations on test pool");

    (pool, dir)
}

// ---------------------------------------------------------------------------
/// Return the current Unix time in seconds.
///
/// In tests this is infallible — `SystemTime::now` always returns a time
/// after `UNIX_EPOCH` on any modern host.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

// ---------------------------------------------------------------------------
// Entity factories — canonical test-data constructors (MAR-101 follow-up)
// ---------------------------------------------------------------------------

use crate::domain::{
    ActivityFeedId, DownloadId, ItemId, LibraryId, ShowId, UserId, WebhookConfigId,
};
use crate::models::activity_feed::NewActivityFeedEntry;
use crate::models::download::NewDownload;
use crate::models::smart_playlist::NewSmartPlaylist;
use crate::models::{
    activity_feed, album, artist, collection, download, favorite, genre, library, media_item,
    media_metadata, metadata_override, person, playback_state, session, share_token,
    smart_playlist, subtitle, tv_season, tv_show, user, webhook_config, ActivityFeedEntry, Album,
    Artist, Collection, Download, Genre, Library, LibraryType, MediaItem, MediaMetadata,
    MetadataOverride, NewAlbum, NewArtist, NewCollection, NewGenre, NewLibrary, NewMediaItem,
    NewMediaMetadata, NewMetadataOverride, NewPerson, NewSession, NewShareToken, NewSubtitle,
    NewTvSeason, NewTvShow, NewUser, NewWebhookConfig, Person, PlaybackState, Session, ShareScope,
    ShareToken, SmartPlaylist, Subtitle, SubtitleSource, TvSeason, TvShow, UpsertPlaybackState,
    User, UserFavorite, WebhookConfig,
};

/// Seed a library with defaults for every non-essential field.
///
/// This is the single source of truth for creating a library in tests. When
/// `NewLibrary` gains a required field, only this function changes — no test
/// call site needs updating.
pub async fn seed_library(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    r#type: LibraryType,
    path: &str,
) -> Library {
    let now = now_secs();
    library::insert(
        handle,
        &NewLibrary {
            name: name.to_owned(),
            r#type,
            path: path.to_owned(),
            trickplay_enabled: true,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_library: insert must succeed")
}

/// Seed a Movie library whose root path is a temporary directory on disk.
///
/// The caller provides the temp dir (and owns its lifetime); the library row
/// points at it. This covers the most common test pattern: "I need a library
/// with a real path on disk so the scanner / path validation can run."
pub async fn seed_movie_library(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    dir: &tempfile::TempDir,
) -> Library {
    seed_library(
        handle,
        name,
        LibraryType::Movie,
        &dir.path().to_string_lossy(),
    )
    .await
}

/// Seed a media item linked to the given library. Uses sensible defaults for
/// size, mtime, and optional fields (no season/album/track). This is the
/// single source of truth for creating a media item in tests.
pub async fn seed_media_item(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    path: &str,
) -> MediaItem {
    let now = now_secs();
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id.clone())
            .path(path.to_owned())
            .size(1_000_000)
            .mtime(now)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("seed_media_item: builder must not fail"),
    )
    .await
    .expect("seed_media_item: insert must succeed")
}

/// Seed a user with sensible defaults.
///
/// `display_name` defaults to `username`. `password_hash` is a hardcoded PHC
/// hash for the string "password" (only meaningful for Argon2id verification
/// tests — most tests treat the hash as an opaque blob).
pub async fn seed_user(
    handle: &crate::write_actor::WriteActorHandle,
    username: &str,
    is_admin: bool,
) -> User {
    let now = now_secs();
    user::insert(
        handle,
        &NewUser {
            username: username.to_owned(),
            password_hash: "$argon2id$v=19$m=65536,t=3,p=4$c29tZXNhbHQ$RdescudvJCsgt3ub+b+dWRWJT1e8LlNnR5GbMfIHrUM"
                .to_owned(),
            display_name: Some(username.to_owned()),
            is_admin,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_user: insert must succeed")
}

/// Seed media metadata for an item with sensible defaults.
///
/// All provider-sourced optional fields default to `None`; `needs_review`
/// defaults to `false`.
pub async fn seed_media_metadata(
    pool: &SqlitePool,
    item_id: &ItemId,
    title: &str,
) -> MediaMetadata {
    let now = now_secs();
    media_metadata::insert(
        pool,
        &NewMediaMetadata::builder()
            .media_item_id(item_id.clone())
            .title(title)
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("seed_media_metadata: builder must not fail"),
    )
    .await
    .expect("seed_media_metadata: insert must succeed")
}

/// Seed a metadata override for an item.
pub async fn seed_metadata_override(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    field_name: &str,
    override_value: &str,
) -> MetadataOverride {
    let now = now_secs();
    metadata_override::insert(
        handle,
        &NewMetadataOverride {
            media_item_id: item_id.clone(),
            field_name: field_name.to_owned(),
            override_value: override_value.to_owned(),
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_metadata_override: insert must succeed")
}

/// Seed a person with sensible defaults.
///
/// `provider_id` and `headshot_url` default to `None`.
pub async fn seed_person(pool: &SqlitePool, name: &str) -> Person {
    let now = now_secs();
    person::insert(
        pool,
        &NewPerson {
            name: name.to_owned(),
            provider_id: None,
            headshot_url: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_person: insert must succeed")
}

/// Seed a genre with sensible defaults.
pub async fn seed_genre(pool: &SqlitePool, name: &str) -> Genre {
    let now = now_secs();
    genre::insert(
        pool,
        &NewGenre {
            name: name.to_owned(),
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_genre: insert must succeed")
}

/// Seed a collection owned by a user with sensible defaults.
pub async fn seed_collection(
    handle: &crate::write_actor::WriteActorHandle,
    owner_user_id: &UserId,
    name: &str,
) -> Collection {
    let now = now_secs();
    collection::insert(
        handle,
        &NewCollection::builder()
            .name(name)
            .owner_user_id(owner_user_id.clone())
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("seed_collection: builder must not fail"),
    )
    .await
    .expect("seed_collection: insert must succeed")
}

/// Seed a TV show linked to a library with sensible defaults.
///
/// `provider_id` and `provider` default to `None`.
pub async fn seed_tv_show(pool: &SqlitePool, library_id: &LibraryId, title: &str) -> TvShow {
    let now = now_secs();
    tv_show::insert(
        pool,
        &NewTvShow {
            library_id: library_id.clone(),
            title: title.to_owned(),
            provider_id: None,
            provider: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_tv_show: insert must succeed")
}

/// Seed a TV season belonging to a show with sensible defaults.
///
/// `provider_id` defaults to `None`.
pub async fn seed_tv_season(pool: &SqlitePool, show_id: &ShowId, season_number: i64) -> TvSeason {
    let now = now_secs();
    tv_season::insert(
        pool,
        &NewTvSeason {
            show_id: show_id.clone(),
            season_number,
            provider_id: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_tv_season: insert must succeed")
}

/// Seed an album with sensible defaults.
///
/// `provider_id` defaults to `None`. An artist matching the album's
/// `artist_id` must exist before calling this factory (the repo validates
/// the FK inside its transaction).
pub async fn seed_album(pool: &SqlitePool, name: &str) -> Album {
    // The album insert requires an existing artist, so create one inline.
    let artist = seed_artist(pool, &format!("{name} Artist")).await;
    let now = now_secs();
    album::insert_via_pool(
        pool,
        &NewAlbum::builder()
            .artist_id(artist.id)
            .title(name)
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("seed_album: builder must not fail"),
    )
    .await
    .expect("seed_album: insert must succeed")
}

/// Seed an artist with sensible defaults.
///
/// `provider_id` and `provider` default to `None`.
pub async fn seed_artist(pool: &SqlitePool, name: &str) -> Artist {
    let now = now_secs();
    artist::insert(
        pool,
        &NewArtist::builder()
            .name(name)
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("seed_artist: builder must not fail"),
    )
    .await
    .expect("seed_artist: insert must succeed")
}

/// Seed a playback state row for a (user, item) pair.
///
/// `completed` defaults to `false`.
pub async fn seed_playback_state(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    user_id: &UserId,
    item_id: &ItemId,
    position_seconds: f64,
    duration_seconds: f64,
) -> PlaybackState {
    let now = now_secs();
    playback_state::upsert(
        pool,
        handle,
        &UpsertPlaybackState {
            user_id: user_id.clone(),
            media_item_id: item_id.clone(),
            position_seconds,
            duration_seconds,
            completed: false,
            updated_at: now,
        },
    )
    .await
    .expect("seed_playback_state: upsert must succeed")
}

/// Seed an authentication session for a user.
///
/// `token` defaults to a fresh UUID v4 string. `created_at` defaults to
/// `now_secs()`. `expires_at` defaults to `created_at + 86400` (24 hours).
pub async fn seed_session(
    handle: &crate::write_actor::WriteActorHandle,
    user_id: &UserId,
) -> Session {
    let now = now_secs();
    let token = uuid::Uuid::new_v4().to_string();
    session::insert(
        handle,
        &NewSession {
            token,
            user_id: user_id.clone(),
            created_at: now,
            expires_at: now + 86_400,
        },
    )
    .await
    .expect("seed_session: insert must succeed")
}

/// Seed a library-scoped share token.
///
/// `token` defaults to a fresh UUID v4 string. `expires_at` and `revoked_at`
/// default to `None`.
pub async fn seed_share_token_library(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    created_by: &UserId,
) -> ShareToken {
    let token = uuid::Uuid::new_v4().to_string();
    share_token::insert(
        handle,
        &NewShareToken {
            token,
            scope: ShareScope::Library,
            library_id: Some(library_id.clone()),
            item_id: None,
            created_by: created_by.clone(),
            created_at: now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("seed_share_token_library: insert must succeed")
}

/// Seed an item-scoped share token.
///
/// `token` defaults to a fresh UUID v4 string. `expires_at` and `revoked_at`
/// default to `None`.
pub async fn seed_share_token_item(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    created_by: &UserId,
) -> ShareToken {
    let token = uuid::Uuid::new_v4().to_string();
    share_token::insert(
        handle,
        &NewShareToken {
            token,
            scope: ShareScope::Item,
            library_id: None,
            item_id: Some(item_id.clone()),
            created_by: created_by.clone(),
            created_at: now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("seed_share_token_item: insert must succeed")
}

/// Seed an embedded subtitle track (e.g. probed from the container).
///
/// `forced` and `is_default` default to `false`. `converted_path` defaults
/// to `None`.
pub async fn seed_subtitle_embedded(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    item_id: &ItemId,
    language: &str,
    format: &str,
    track_index: i64,
) -> Subtitle {
    let now = now_secs();
    subtitle::insert_or_ignore(
        handle,
        &NewSubtitle {
            media_item_id: item_id.clone(),
            language: Some(language.to_owned()),
            format: format.to_owned(),
            source: SubtitleSource::Embedded,
            forced: false,
            is_default: false,
            track_index: Some(track_index),
            file_path: None,
            converted_path: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_subtitle_embedded: insert_or_ignore must succeed");

    // `insert_or_ignore` does not return the row. Query back by the known
    // (item, source, track_index) tuple to return the full entity.
    let rows = subtitle::find_by_media_item_id(pool, item_id.clone())
        .await
        .expect("seed_subtitle_embedded: find_by_media_item_id must succeed");
    rows.into_iter()
        .find(|s| s.track_index == Some(track_index))
        .expect("seed_subtitle_embedded: row must exist after insert")
}

/// Seed an external subtitle sidecar file.
///
/// `forced` and `is_default` default to `false`. `converted_path` defaults
/// to `None`.
pub async fn seed_subtitle_external(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    item_id: &ItemId,
    language: &str,
    format: &str,
    file_path: &str,
) -> Subtitle {
    let now = now_secs();
    let file_path_owned = file_path.to_owned();
    subtitle::insert_or_ignore(
        handle,
        &NewSubtitle {
            media_item_id: item_id.clone(),
            language: Some(language.to_owned()),
            format: format.to_owned(),
            source: SubtitleSource::External,
            forced: false,
            is_default: false,
            track_index: None,
            file_path: Some(file_path_owned.clone()),
            converted_path: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_subtitle_external: insert_or_ignore must succeed");

    // `insert_or_ignore` does not return the row. Query back by the known
    // (item, file_path) to return the full entity.
    let rows = subtitle::find_by_media_item_id(pool, item_id.clone())
        .await
        .expect("seed_subtitle_external: find_by_media_item_id must succeed");
    rows.into_iter()
        .find(|s| s.file_path.as_deref() == Some(&file_path_owned))
        .expect("seed_subtitle_external: row must exist after insert")
}

/// Seed a smart playlist owned by a user with sensible defaults.
///
/// `sort` defaults to `"path"`. `rules` defaults to an empty JSON array.
pub async fn seed_smart_playlist(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    owner_user_id: &UserId,
) -> SmartPlaylist {
    let now = now_secs();
    smart_playlist::insert(
        handle,
        &NewSmartPlaylist::builder()
            .owner_user_id(owner_user_id.clone())
            .name(name)
            .rules(serde_json::json!([]))
            .sort_order(Some("path".to_owned()))
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("seed_smart_playlist: builder must not fail"),
    )
    .await
    .expect("seed_smart_playlist: insert must succeed")
}

/// Seed an activity-feed entry with explicit values.
///
/// `id` is auto-generated (UUID v7). Every field is caller-supplied — no
/// defaults beyond the id.
pub async fn seed_activity_feed_entry(
    pool: &SqlitePool,
    event_name: &str,
    event_data: &str,
    created_at: i64,
) -> ActivityFeedEntry {
    activity_feed::insert(
        pool,
        &NewActivityFeedEntry {
            id: ActivityFeedId::new(),
            event_name: event_name.to_owned(),
            event_data: event_data.to_owned(),
            created_at,
        },
    )
    .await
    .expect("seed_activity_feed_entry: insert must succeed")
}

/// Seed a download record.
///
/// `id` is auto-generated (UUID v7, matching the cache file stem convention
/// ADR-030 decision 7). `created_at` defaults to `now_secs()`.
#[allow(clippy::too_many_arguments)]
pub async fn seed_download(
    handle: &crate::write_actor::WriteActorHandle,
    user_id: &UserId,
    media_item_id: &ItemId,
    device_id: &str,
    file_path: &str,
    file_size: i64,
    expires_at: i64,
) -> Download {
    let now = now_secs();
    download::insert(
        handle,
        DownloadId::new(),
        &NewDownload {
            user_id: user_id.clone(),
            media_item_id: media_item_id.clone(),
            device_id: device_id.to_owned(),
            file_path: file_path.to_owned(),
            file_size,
            created_at: now,
            expires_at,
        },
    )
    .await
    .expect("seed_download: insert must succeed")
}

/// Seed a webhook configuration.
///
/// `id` is auto-generated (UUID v7). `created_at` defaults to `now_secs()`.
/// The repo always inserts `enabled = 1` — no additional `enabled` field
/// exists on the input struct.
pub async fn seed_webhook_config(
    handle: &crate::write_actor::WriteActorHandle,
    url: &str,
    event_filter: &[&str],
    created_by: &UserId,
) -> WebhookConfig {
    let now = now_secs();
    webhook_config::insert(
        handle,
        &NewWebhookConfig::from_event_types(
            WebhookConfigId::new(),
            url.to_owned(),
            event_filter.iter().map(|s| s.to_string()).collect(),
            created_by.clone(),
            now,
        ),
    )
    .await
    .expect("seed_webhook_config: insert must succeed")
}

/// Seed a user favorite (watchlist entry).
///
/// Idempotent: if the (user, item) pair is already favorited, the existing
/// row is returned unchanged. `created_at` is set by the repo internally.
pub async fn seed_user_favorite(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    user_id: &UserId,
    media_item_id: &ItemId,
) -> UserFavorite {
    favorite::add(pool, handle, user_id.clone(), media_item_id.clone())
        .await
        .expect("seed_user_favorite: add must succeed")
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

/// Write an executable fake-`ffprobe` shell script into `dir` that runs
/// `body` when invoked. Lets tests exercise the full subprocess path
/// without a real ffprobe (which may not exist in CI).
///
/// Uses a `#!/bin/sh` shebang — Linux-only (matching the project's target
/// platform).
pub fn write_fake_ffprobe(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join("fake-ffprobe");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write fake ffprobe");
    let mut perms = std::fs::metadata(&path)
        .expect("stat fake ffprobe")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).expect("chmod fake ffprobe");
    path
}
