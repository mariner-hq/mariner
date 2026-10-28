#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Shared test helpers for model repository tests.
//!
//! Provides an in-memory SQLite pool with migrations applied,
//! so each model-file test module can get a ready-to-use pool
//! without duplicating the setup boilerplate.
//!
//! # Entity factories
//!
//! Every test that needs a library, media item, or other domain entity should
//! use the factory functions below instead of constructing `NewLibrary` /
//! `NewMediaItem` /... by hand. When a schema field is added, only the
//! factory changes — no test call site needs updating.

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
/// `SqlitePool` is `Arc`-backed — `db.pool.clone` is cheap.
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

impl TestDb {
    /// The on-disk path of the test database file (for snapshot/restore tests).
    pub fn db_path(&self) -> std::path::PathBuf {
        self._dir.path().join("test.db")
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
// Entity factories — canonical test-data constructors
// ---------------------------------------------------------------------------

use crate::models::activity_feed::NewActivityFeedEntry;
use crate::models::download::NewDownload;
use crate::models::media_metadata::UpsertMetadata;
use crate::models::smart_playlist::NewSmartPlaylist;
use crate::models::ModelError;
use crate::models::{
    activity_feed, collection, download, favorite, library, media_item, media_metadata,
    media_request, metadata_override, playback_state, provider_id, session, share_token,
    smart_playlist, subtitle, tv_season, user, webhook_config, ActivityFeedEntry, Album, Artist,
    Collection, Company, Download, Genre, Library, LibraryType, LinkToAlbumParams,
    LinkToSeasonParams, MediaItem, MediaItemCast, MediaItemCrew, MediaItemGenre, MediaMetadata,
    MediaRequest, MetadataOverride, NewAlbum, NewArtist, NewCollection, NewGenre, NewLibrary,
    NewMediaItem, NewMediaItemCast, NewMediaItemCrew, NewMediaItemGenre, NewMediaMetadata,
    NewMediaRequest, NewMetadataOverride, NewPerson, NewProviderId, NewSession, NewShareToken,
    NewSubtitle, NewTvSeason, NewTvShow, NewUser, NewWebhookConfig, Person, PlaybackState,
    ProviderIdEntity, RequestMediaType, RequestSource, Session, ShareScope, ShareToken,
    SmartPlaylist, Subtitle, SubtitleSource, TvSeason, TvShow, UncreditCastParams,
    UncreditCrewParams, UpdateMediaMetadata, UpsertPlaybackState, User, UserFavorite,
    WebhookConfig,
};
use crate::write_actor::{SqlValue, TableName, WritePriority};
use crate::{
    ActivityFeedId, AlbumId, ArtistId, CompanyId, DownloadId, GenreId, ImageId, ItemId, LibraryId,
    MediaItemCastId, MediaItemCompanyId, MediaItemCrewId, MediaItemGenreId, MediaMetadataId,
    PersonId, SeasonId, ShowId, UserId, WebhookConfigId,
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

/// Options for [`seed_media_item_with`] — every field defaults to the
/// factory's sensible values; tests override only what they need (:
/// one canonical factory, no inline `NewMediaItem::builder` literals).
#[derive(Debug, Clone)]
pub struct SeedMediaItemOptions {
    pub size: i64,
    pub mtime: i64,
    pub season_id: Option<SeasonId>,
    pub episode_number: Option<i64>,
    pub album_id: Option<AlbumId>,
    pub track_number: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Default for SeedMediaItemOptions {
    fn default() -> Self {
        let now = now_secs();
        Self {
            size: 1_000_000,
            mtime: now,
            season_id: None,
            episode_number: None,
            album_id: None,
            track_number: None,
            created_at: now,
            updated_at: now,
        }
    }
}

/// Seed a media item linked to the given library. Uses sensible defaults for
/// size, mtime, and optional fields (no season/album/track). This is the
/// single source of truth for creating a media item in tests.
pub async fn seed_media_item(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    path: &str,
) -> MediaItem {
    seed_media_item_with(handle, library_id, path, SeedMediaItemOptions::default()).await
}

/// Seed a media item with explicit options (season/episode/album/track links,
/// size, timestamps) — the escape hatch for the rare test that needs more
/// than [`seed_media_item`]'s defaults. Still the single factory.
pub async fn seed_media_item_with(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    path: &str,
    options: SeedMediaItemOptions,
) -> MediaItem {
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id.clone())
            .path(path.to_owned())
            .size(options.size)
            .mtime(options.mtime)
            .season_id(options.season_id)
            .episode_number(options.episode_number)
            .album_id(options.album_id)
            .track_number(options.track_number)
            .created_at(options.created_at)
            .updated_at(options.updated_at)
            .build()
            .expect("seed_media_item_with: builder must not fail"),
    )
    .await
    .expect("seed_media_item_with: insert must succeed")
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

/// Optional provider fields for [`seed_media_metadata_with`].
#[derive(Debug, Clone, Default)]
pub struct SeedMediaMetadata {
    pub provider: Option<String>,
    pub provider_id: Option<String>,
    pub content_rating: Option<String>,
    pub needs_review: bool,
}

/// Seed media metadata for an item with sensible defaults.
///
/// All provider-sourced optional fields default to `None`; `needs_review`
/// defaults to `false`.
pub async fn seed_media_metadata(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    title: &str,
) -> MediaMetadata {
    seed_media_metadata_with(handle, item_id, title, SeedMediaMetadata::default()).await
}

/// Seed a media metadata row with optional provider identity / rating /
/// needs-review flags. Tests use this instead of spelling out the
/// `NewMediaMetadata` builder (factory convention).
pub async fn seed_media_metadata_with(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    title: &str,
    extra: SeedMediaMetadata,
) -> MediaMetadata {
    let now = now_secs();
    let id = MediaMetadataId::new();
    let opt_text = |value: &Option<String>| match value {
        Some(v) => SqlValue::text(v),
        None => SqlValue::null(),
    };
    handle
        .upsert(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec![
                "id",
                "media_item_id",
                "title",
                "year",
                "runtime",
                "overview",
                "poster_url",
                "backdrop_url",
                "provider_id",
                "provider",
                "release_date",
                "vote_average",
                "vote_count",
                "content_rating",
                "needs_review",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(item_id.to_string()),
                SqlValue::text(title),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                opt_text(&extra.provider_id),
                opt_text(&extra.provider),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                opt_text(&extra.content_rating),
                SqlValue::integer(i64::from(extra.needs_review)),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["media_item_id"],
            vec![
                "title",
                "year",
                "runtime",
                "overview",
                "poster_url",
                "backdrop_url",
                "provider_id",
                "provider",
                "release_date",
                "vote_average",
                "vote_count",
                "content_rating",
                "needs_review",
                "updated_at",
            ],
        )
        .await
        .expect("seed_media_metadata: upsert must succeed");
    MediaMetadata {
        id,
        media_item_id: item_id.clone(),
        title: title.to_owned(),
        year: None,
        runtime: None,
        overview: None,
        poster_url: None,
        backdrop_url: None,
        provider_id: extra.provider_id,
        provider: extra.provider,
        release_date: None,
        vote_average: None,
        vote_count: None,
        content_rating: extra.content_rating,
        needs_review: extra.needs_review,
        tagline: None,
        status: None,
        original_language: None,
        original_country: None,
        budget: None,
        revenue: None,
        mariner_score: None,
        mariner_popularity: None,
        created_at: now,
        updated_at: now,
    }
}

/// Seed a media item whose artwork exists ONLY in the metadata `poster_url`
/// column — no `media_item_images` row. The image service materializes an
/// artwork row for this shape on first serve.
pub async fn seed_item_with_stored_poster(
    handle: &crate::write_actor::WriteActorHandle,
    title: &str,
    poster_url: &str,
) -> ItemId {
    let lib = seed_library(handle, "Movies", LibraryType::Movie, "").await;
    let item = seed_media_item(handle, &lib.id, "/movies/stored-poster.mkv").await;
    let now = now_secs();
    insert_media_metadata(
        handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title(title.to_owned())
            .poster_url(Some(poster_url.to_owned()))
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("valid metadata"),
    )
    .await
    .expect("seed stored-poster metadata");
    item.id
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

/// Seed a provider score row through the WriteActor (test factory).
pub async fn seed_provider_score(
    handle: &crate::write_actor::WriteActorHandle,
    score: &crate::models::provider_score::NewProviderScore,
) {
    let now = now_secs();
    handle
        .upsert(
            WritePriority::Low,
            TableName::ProviderScores,
            vec![
                "id",
                "entity_type",
                "entity_id",
                "provider",
                "metric",
                "value",
                "scale_min",
                "scale_max",
                "sample_size",
                "normalized",
                "updated_at",
            ],
            vec![
                SqlValue::text(crate::ProviderScoreRowId::new().to_string()),
                SqlValue::text(score.entity.as_str()),
                SqlValue::text(score.entity_id.clone()),
                SqlValue::text(score.provider.to_ascii_lowercase()),
                SqlValue::text(score.metric.as_str()),
                SqlValue::real(score.value),
                SqlValue::real(score.scale_min),
                SqlValue::real(score.scale_max),
                SqlValue::opt_integer(score.sample_size),
                SqlValue::real(score.normalized()),
                SqlValue::integer(now),
            ],
            vec!["entity_type", "entity_id", "provider", "metric"],
            vec![
                "value",
                "scale_min",
                "scale_max",
                "sample_size",
                "normalized",
                "updated_at",
            ],
        )
        .await
        .expect("seed_provider_score: upsert must succeed");
}

/// Seed a person with sensible defaults.
/// `provider_id` and `headshot_url` default to `None`.
pub async fn seed_person(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Person {
    let now = now_secs();
    let id = PersonId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::People,
            vec![
                "id",
                "name",
                "provider_id",
                "headshot_url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(name),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_person: insert must succeed");
    Person {
        id,
        name: name.to_owned(),
        provider_id: None,
        headshot_url: None,
        created_at: now,
        updated_at: now,
    }
}

/// Seed a person with a stored headshot URL — the stored-column shape (the
/// fast-path column exists; no `people_images` row yet).
pub async fn seed_person_with_headshot(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    headshot_url: &str,
) -> Person {
    let now = now_secs();
    let id = PersonId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::People,
            vec![
                "id",
                "name",
                "provider_id",
                "headshot_url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(name),
                SqlValue::null(),
                SqlValue::text(headshot_url),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_person_with_headshot: insert must succeed");
    Person {
        id,
        name: name.to_owned(),
        provider_id: None,
        headshot_url: Some(headshot_url.to_owned()),
        created_at: now,
        updated_at: now,
    }
}

/// Insert a `people_images` headshot row through the write actor —
/// idempotent on `ON CONFLICT(person_id, kind, url)`. Returns the row's id.
pub async fn seed_person_image(
    handle: &crate::write_actor::WriteActorHandle,
    person_id: &PersonId,
    url: &str,
) -> String {
    let now = now_secs();
    let id = ImageId::new();
    handle
        .upsert(
            WritePriority::Low,
            TableName::PeopleImages,
            vec![
                "id",
                "person_id",
                "kind",
                "provider",
                "url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(person_id.to_string()),
                SqlValue::text("headshot"),
                SqlValue::text("tmdb"),
                SqlValue::text(url),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["person_id", "kind", "url"],
            vec!["updated_at"],
        )
        .await
        .expect("seed_person_image: upsert must succeed");
    id.to_string()
}

/// Insert a `media_item_images` row through the write actor — idempotent on
/// `ON CONFLICT(media_item_id, kind, url)`. Returns the row's id.
pub async fn seed_item_image(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    kind: &str,
    url: &str,
) -> String {
    let now = now_secs();
    let id = ImageId::new();
    handle
        .upsert(
            WritePriority::Low,
            TableName::MediaItemImages,
            vec![
                "id",
                "media_item_id",
                "kind",
                "provider",
                "url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(item_id.to_string()),
                SqlValue::text(kind),
                SqlValue::text("tmdb"),
                SqlValue::text(url),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["media_item_id", "kind", "url"],
            vec!["updated_at"],
        )
        .await
        .expect("seed_item_image: upsert must succeed");
    id.to_string()
}

/// Same as [`seed_item_image`] but with an explicit score — lets tests choose
/// which row is best-of-kind regardless of insertion order.
pub async fn seed_item_image_scored(
    handle: &crate::write_actor::WriteActorHandle,
    item_id: &ItemId,
    kind: &str,
    url: &str,
    score: f64,
) -> String {
    let now = now_secs();
    let id = ImageId::new();
    handle
        .upsert(
            WritePriority::Low,
            TableName::MediaItemImages,
            vec![
                "id",
                "media_item_id",
                "kind",
                "provider",
                "url",
                "score",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(item_id.to_string()),
                SqlValue::text(kind),
                SqlValue::text("tmdb"),
                SqlValue::text(url),
                SqlValue::real(score),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["media_item_id", "kind", "url"],
            vec!["updated_at"],
        )
        .await
        .expect("seed_item_image_scored: upsert must succeed");
    id.to_string()
}

/// Seed a genre with sensible defaults.
pub async fn seed_genre(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Genre {
    let now = now_secs();
    let id = GenreId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Genres,
            vec!["id", "name", "created_at", "updated_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(name),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_genre: insert must succeed");
    Genre {
        id,
        name: name.to_owned(),
        created_at: now,
        updated_at: now,
    }
}

/// Seed a company with sensible defaults.
pub async fn seed_company(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Company {
    let now = now_secs();
    let id = CompanyId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Companies,
            vec![
                "id",
                "name",
                "provider_id",
                "slug",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(name),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_company: insert must succeed");
    Company {
        id,
        name: name.to_owned(),
        provider_id: None,
        slug: None,
        created_at: now,
        updated_at: now,
    }
}

/// Seed a media-item/company join row with sensible defaults.
pub async fn seed_media_item_company(
    handle: &crate::write_actor::WriteActorHandle,
    media_item_id: &ItemId,
    company_id: &CompanyId,
) -> MediaItemCompanyId {
    let now = now_secs();
    let id = MediaItemCompanyId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::MediaItemCompanies,
            vec!["id", "media_item_id", "company_id", "created_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(media_item_id.to_string()),
                SqlValue::text(company_id.to_string()),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_media_item_company: insert must succeed");
    id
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
/// `provider_id` and `provider` default to `None`; `content_rating` is
/// `None` unless given (used by parental-control tests to seed a restricted
/// show).
pub async fn seed_tv_show(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    title: &str,
    content_rating: Option<&str>,
) -> TvShow {
    let now = now_secs();
    let id = ShowId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::TvShows,
            vec![
                "id",
                "library_id",
                "title",
                "provider_id",
                "provider",
                "poster_url",
                "overview",
                "year",
                "content_rating",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(library_id.to_string()),
                SqlValue::text(title),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                content_rating
                    .map(SqlValue::text)
                    .unwrap_or(SqlValue::null()),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_tv_show: insert must succeed");
    TvShow {
        id,
        library_id: library_id.clone(),
        title: title.to_owned(),
        provider_id: None,
        provider: None,
        poster_url: None,
        backdrop_url: None,
        overview: None,
        year: None,
        content_rating: content_rating.map(str::to_owned),
        status: None,
        original_language: None,
        original_country: None,
        original_network: None,
        first_aired: None,
        last_aired: None,
        next_aired: None,
        average_runtime: None,
        score: None,
        mariner_score: None,
        mariner_popularity: None,
        created_at: now,
        updated_at: now,
    }
}

/// Seed a TV show carrying real provider metadata, so it passes the presentability rule
/// presentability predicate without needing any enriched episodes.
pub async fn seed_enriched_tv_show(
    handle: &crate::write_actor::WriteActorHandle,
    library_id: &LibraryId,
    title: &str,
    content_rating: Option<&str>,
) -> TvShow {
    let mut show = seed_tv_show(handle, library_id, title, content_rating).await;
    handle
        .update(
            WritePriority::Low,
            TableName::TvShows,
            vec!["provider_id", "provider"],
            vec![
                SqlValue::text(format!("test-{}", title)),
                SqlValue::text("test"),
            ],
            vec!["id"],
            vec![SqlValue::text(show.id.to_string())],
        )
        .await
        .expect("seed_enriched_tv_show: update must succeed");
    show.provider_id = Some(format!("test-{title}"));
    show.provider = Some("test".to_owned());
    show
}

/// Seed a TV season belonging to a show with sensible defaults.
///
/// `provider_id` defaults to `None`.
pub async fn seed_tv_season(
    handle: &crate::write_actor::WriteActorHandle,
    show_id: &ShowId,
    season_number: i64,
) -> TvSeason {
    let now = now_secs();
    let id = SeasonId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::TvSeasons,
            vec![
                "id",
                "show_id",
                "season_number",
                "provider_id",
                "poster_url",
                "overview",
                "name",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(show_id.to_string()),
                SqlValue::integer(season_number),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_tv_season: insert must succeed");
    TvSeason {
        id,
        show_id: show_id.clone(),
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

/// Seed an album with sensible defaults.
///
/// `provider_id` defaults to `None`. An artist matching the album's
/// `artist_id` must exist before calling this factory (the repo validates
/// the FK inside its transaction).
pub async fn seed_album(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Album {
    // The album insert requires an existing artist, so create one inline.
    let artist = seed_artist(handle, &format!("{name} Artist")).await;
    let now = now_secs();
    let id = AlbumId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Albums,
            vec![
                "id",
                "artist_id",
                "title",
                "year",
                "provider_id",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(artist.id.to_string()),
                SqlValue::text(name),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_album: insert must succeed");
    Album {
        id,
        artist_id: artist.id,
        title: name.to_owned(),
        year: None,
        provider_id: None,
        created_at: now,
        updated_at: now,
    }
}

/// Seed an artist with sensible defaults.
///
/// `provider_id` and `provider` default to `None`.
pub async fn seed_artist(handle: &crate::write_actor::WriteActorHandle, name: &str) -> Artist {
    let now = now_secs();
    let id = ArtistId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Artists,
            vec![
                "id",
                "name",
                "provider_id",
                "provider",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(name),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
        )
        .await
        .expect("seed_artist: insert must succeed");
    Artist {
        id,
        name: name.to_owned(),
        provider_id: None,
        provider: None,
        created_at: now,
        updated_at: now,
    }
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
/// `now_secs`. `expires_at` defaults to `created_at + 86400` (24 hours).
pub async fn seed_session(
    handle: &crate::write_actor::WriteActorHandle,
    user_id: &UserId,
) -> Session {
    let now = now_secs();
    let token = uuid::Uuid::new_v4().to_string();
    session::insert(
        handle,
        &NewSession {
            id: crate::SessionId::new(),
            token,
            user_id: user_id.clone(),
            created_at: now,
            expires_at: now + 86_400,
        },
    )
    .await
    .expect("seed_session: insert must succeed")
}

/// Seed a client device for a user (fresh token + a neutral label).
pub async fn seed_device(
    handle: &crate::write_actor::WriteActorHandle,
    user_id: &UserId,
) -> crate::models::Device {
    let now = now_secs();
    crate::models::device::insert(
        handle,
        &crate::models::NewDevice {
            id: crate::DeviceId::new(),
            user_id: user_id.clone(),
            token: uuid::Uuid::new_v4().to_string(),
            kind: "web".to_owned(),
            label: Some("Test device".to_owned()),
            platform: Some("Test".to_owned()),
            browser: Some("Test".to_owned()),
            model: None,
            first_seen_at: now,
            last_seen_at: now,
        },
    )
    .await
    .expect("seed_device: insert must succeed")
}

/// Seed a scheduled task with an hourly interval.
pub async fn seed_scheduled_task(
    handle: &crate::write_actor::WriteActorHandle,
    kind: &str,
    subject: Option<&str>,
) -> crate::models::ScheduledTask {
    let now = now_secs();
    let schedule = serde_json::to_string(&crate::models::ScheduleSpec::Interval { seconds: 3600 })
        .expect("seed_scheduled_task: schedule serializes");
    crate::models::scheduled_task::insert(
        handle,
        &crate::models::NewScheduledTask {
            id: crate::ScheduledTaskId::new(),
            kind: kind.to_owned(),
            subject: subject.map(str::to_owned),
            config: "{}".to_owned(),
            schedule,
            enabled: true,
            next_run_at: Some(now + 3600),
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_scheduled_task: insert must succeed")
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

/// Seed a server-scoped share token (grants every library).
pub async fn seed_share_token_server(
    handle: &crate::write_actor::WriteActorHandle,
    created_by: &UserId,
) -> ShareToken {
    let token = uuid::Uuid::new_v4().to_string();
    share_token::insert(
        handle,
        &NewShareToken {
            token,
            scope: ShareScope::Server,
            library_id: None,
            item_id: None,
            created_by: created_by.clone(),
            created_at: now_secs(),
            expires_at: None,
        },
    )
    .await
    .expect("seed_share_token_server: insert must succeed")
}

/// Seed a provider-snapshot media request (pending).
pub async fn seed_media_request_provider(
    handle: &crate::write_actor::WriteActorHandle,
    requested_by: &UserId,
    provider: &str,
    provider_id: &str,
    title: &str,
    year: Option<i64>,
) -> MediaRequest {
    let now = now_secs();
    media_request::insert(
        handle,
        &NewMediaRequest {
            requested_by: requested_by.clone(),
            source: RequestSource::Provider,
            provider: Some(provider.to_owned()),
            provider_id: Some(provider_id.to_owned()),
            media_type: Some(RequestMediaType::Movie),
            title: title.to_owned(),
            description: None,
            overview: None,
            year,
            poster_url: None,
            runtime_minutes: None,
            release_date: None,
            content_rating: None,
            vote_average: None,
            vote_count: None,
            note: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_media_request_provider: insert must succeed")
}

/// Seed a manual media request (pending).
pub async fn seed_media_request_manual(
    handle: &crate::write_actor::WriteActorHandle,
    requested_by: &UserId,
    title: &str,
    description: Option<&str>,
) -> MediaRequest {
    let now = now_secs();
    media_request::insert(
        handle,
        &NewMediaRequest {
            requested_by: requested_by.clone(),
            source: RequestSource::Manual,
            provider: None,
            provider_id: None,
            media_type: None,
            title: title.to_owned(),
            description: description.map(str::to_owned),
            overview: None,
            year: None,
            poster_url: None,
            runtime_minutes: None,
            release_date: None,
            content_rating: None,
            vote_average: None,
            vote_count: None,
            note: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_media_request_manual: insert must succeed")
}

/// Seed one `provider_ids` row — used to prove the admin inbox's
/// “already in library” link.
pub async fn seed_provider_id(
    handle: &crate::write_actor::WriteActorHandle,
    entity_type: ProviderIdEntity,
    entity_id: &str,
    provider: &str,
    provider_key: &str,
) {
    provider_id::upsert_many(
        handle,
        &[NewProviderId {
            entity_type,
            entity_id: entity_id.to_owned(),
            provider: provider.to_owned(),
            provider_key: provider_key.to_owned(),
        }],
    )
    .await
    .expect("seed_provider_id: upsert must succeed");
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
            title: None,
            format: format.to_owned(),
            source: SubtitleSource::Embedded,
            forced: false,
            is_default: false,
            hearing_impaired: false,
            track_index: Some(track_index),
            file_path: None,
            converted_path: None,
            provider: None,
            provider_file_id: None,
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
            title: None,
            format: format.to_owned(),
            source: SubtitleSource::External,
            forced: false,
            is_default: false,
            hearing_impaired: false,
            track_index: None,
            file_path: Some(file_path_owned.clone()),
            converted_path: None,
            provider: None,
            provider_file_id: None,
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
            .rules(serde_json::Value::Null)
            .sorts(None)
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
            user_id: None,
        },
    )
    .await
    .expect("seed_activity_feed_entry: insert must succeed")
}

/// Seed a download record.
///
/// `id` is auto-generated (UUID v7, matching the cache file stem convention).
/// `created_at` defaults to `now_secs`.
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
            tier_name: None,
            subtitle_track_id: None,
            created_at: now,
            expires_at,
        },
    )
    .await
    .expect("seed_download: insert must succeed")
}

/// Seed a webhook configuration.
///
/// `id` is auto-generated (UUID v7). `created_at` defaults to `now_secs`.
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
// Actor-backed write helpers (test-only equivalents of removed repo writers)
// ---------------------------------------------------------------------------

pub async fn insert_media_metadata(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewMediaMetadata,
) -> Result<MediaMetadata, ModelError> {
    let id = MediaMetadataId::new();
    let vote_average = match new.vote_average() {
        Some(v) => SqlValue::real(v),
        None => SqlValue::null(),
    };
    handle
        .insert(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec![
                "id",
                "media_item_id",
                "title",
                "year",
                "runtime",
                "overview",
                "poster_url",
                "backdrop_url",
                "provider_id",
                "provider",
                "release_date",
                "vote_average",
                "vote_count",
                "content_rating",
                "needs_review",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.media_item_id().to_string()),
                SqlValue::text(new.title()),
                SqlValue::opt_integer(new.year()),
                SqlValue::opt_integer(new.runtime()),
                SqlValue::opt_text(new.overview()),
                SqlValue::opt_text(new.poster_url()),
                SqlValue::opt_text(new.backdrop_url()),
                SqlValue::opt_text(new.provider_id()),
                SqlValue::opt_text(new.provider()),
                SqlValue::opt_text(new.release_date()),
                vote_average,
                SqlValue::opt_integer(new.vote_count()),
                SqlValue::opt_text(new.content_rating()),
                SqlValue::integer(if new.needs_review() { 1 } else { 0 }),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(MediaMetadata {
        id,
        media_item_id: new.media_item_id(),
        title: new.title().to_owned(),
        year: new.year(),
        runtime: new.runtime(),
        overview: new.overview().map(str::to_owned),
        poster_url: new.poster_url().map(str::to_owned),
        backdrop_url: new.backdrop_url().map(str::to_owned),
        provider_id: new.provider_id().map(str::to_owned),
        provider: new.provider().map(str::to_owned),
        release_date: new.release_date().map(str::to_owned),
        vote_average: new.vote_average(),
        vote_count: new.vote_count(),
        content_rating: new.content_rating().map(str::to_owned),
        needs_review: new.needs_review(),
        tagline: None,
        status: None,
        original_language: None,
        original_country: None,
        budget: None,
        revenue: None,
        mariner_score: None,
        mariner_popularity: None,
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

pub async fn update_media_metadata(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    fields: &UpdateMediaMetadata,
) -> Result<MediaMetadata, ModelError> {
    let now = now_secs();
    let vote_average = match fields.vote_average {
        Some(v) => SqlValue::real(v),
        None => SqlValue::null(),
    };
    handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec![
                "title",
                "year",
                "runtime",
                "overview",
                "poster_url",
                "provider_id",
                "provider",
                "release_date",
                "vote_average",
                "vote_count",
                "content_rating",
                "needs_review",
                "updated_at",
            ],
            vec![
                SqlValue::text(&fields.title),
                SqlValue::opt_integer(fields.year),
                SqlValue::opt_integer(fields.runtime),
                SqlValue::opt_text(fields.overview.as_deref()),
                SqlValue::opt_text(fields.poster_url.as_deref()),
                SqlValue::opt_text(fields.provider_id.as_deref()),
                SqlValue::opt_text(fields.provider.as_deref()),
                SqlValue::opt_text(fields.release_date.as_deref()),
                vote_average,
                SqlValue::opt_integer(fields.vote_count),
                SqlValue::opt_text(fields.content_rating.as_deref()),
                SqlValue::integer(if fields.needs_review { 1 } else { 0 }),
                SqlValue::integer(now),
            ],
            vec!["media_item_id"],
            vec![SqlValue::text(fields.media_item_id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    media_metadata::find_by_media_item_id(pool, fields.media_item_id.clone()).await
}

pub async fn upsert_media_metadata(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    params: UpsertMetadata<'_>,
) -> Result<MediaMetadata, ModelError> {
    let now = now_secs();
    let id = MediaMetadataId::new();
    handle
        .upsert(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec![
                "id",
                "media_item_id",
                "title",
                "year",
                "runtime",
                "overview",
                "poster_url",
                "provider_id",
                "provider",
                "release_date",
                "vote_average",
                "vote_count",
                "content_rating",
                "needs_review",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(params.media_item_id.to_string()),
                SqlValue::text(&params.metadata.title),
                SqlValue::opt_integer(params.metadata.year),
                SqlValue::opt_integer(params.metadata.runtime),
                SqlValue::opt_text(params.metadata.overview.as_deref()),
                SqlValue::opt_text(params.metadata.poster_url.as_deref()),
                SqlValue::text(&params.metadata.provider_id),
                SqlValue::text(&params.metadata.provider),
                SqlValue::opt_text(params.metadata.release_date.as_deref()),
                match params.metadata.vote_average {
                    Some(v) => SqlValue::real(v),
                    None => SqlValue::null(),
                },
                SqlValue::opt_integer(params.metadata.vote_count),
                SqlValue::opt_text(params.metadata.content_rating.as_deref()),
                SqlValue::integer(if params.needs_review { 1 } else { 0 }),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["media_item_id"],
            vec![
                "title",
                "year",
                "runtime",
                "overview",
                "poster_url",
                "provider_id",
                "provider",
                "release_date",
                "vote_average",
                "vote_count",
                "content_rating",
                "needs_review",
                "updated_at",
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    // Read back the persisted row: ON CONFLICT (media_item_id) DO UPDATE keeps
    // the existing id and created_at stable, which the actor's u64 rows-affected
    // reply cannot report.
    media_metadata::find_by_media_item_id(pool, params.media_item_id.clone()).await
}

pub async fn insert_tv_show(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewTvShow,
) -> Result<TvShow, ModelError> {
    let id = ShowId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::TvShows,
            vec![
                "id",
                "library_id",
                "title",
                "provider_id",
                "provider",
                "poster_url",
                "overview",
                "year",
                "content_rating",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.library_id.to_string()),
                SqlValue::text(&new.title),
                SqlValue::opt_text(new.provider_id.as_deref()),
                SqlValue::opt_text(new.provider.as_deref()),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(TvShow {
        id,
        library_id: new.library_id.clone(),
        title: new.title.clone(),
        provider_id: new.provider_id.clone(),
        provider: new.provider.clone(),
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
        mariner_score: None,
        mariner_popularity: None,
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

pub async fn insert_tv_season(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewTvSeason,
) -> Result<TvSeason, ModelError> {
    let id = SeasonId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::TvSeasons,
            vec![
                "id",
                "show_id",
                "season_number",
                "provider_id",
                "poster_url",
                "overview",
                "name",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.show_id.to_string()),
                SqlValue::integer(new.season_number),
                SqlValue::opt_text(new.provider_id.as_deref()),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(TvSeason {
        id,
        show_id: new.show_id.clone(),
        season_number: new.season_number,
        provider_id: new.provider_id.clone(),
        poster_url: None,
        backdrop_url: None,
        overview: None,
        name: None,
        year: None,
        air_date: None,
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

pub async fn insert_artist(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewArtist,
) -> Result<Artist, ModelError> {
    let id = ArtistId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Artists,
            vec![
                "id",
                "name",
                "provider_id",
                "provider",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.name()),
                SqlValue::opt_text(new.provider_id()),
                SqlValue::opt_text(new.provider()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(Artist {
        id,
        name: new.name().to_owned(),
        provider_id: new.provider_id().map(str::to_owned),
        provider: new.provider().map(str::to_owned),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

pub async fn insert_genre(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewGenre,
) -> Result<Genre, ModelError> {
    let id = GenreId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Genres,
            vec!["id", "name", "created_at", "updated_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(&new.name),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(Genre {
        id,
        name: new.name.clone(),
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

pub async fn insert_genres_batch(
    handle: &crate::write_actor::WriteActorHandle,
    genres: &[NewGenre],
) -> Result<Vec<Genre>, ModelError> {
    let mut out = Vec::with_capacity(genres.len());
    for g in genres {
        out.push(insert_genre(handle, g).await?);
    }
    Ok(out)
}

pub async fn insert_person(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewPerson,
) -> Result<Person, ModelError> {
    let id = PersonId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::People,
            vec![
                "id",
                "name",
                "provider_id",
                "headshot_url",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(&new.name),
                SqlValue::opt_text(new.provider_id.as_deref()),
                SqlValue::opt_text(new.headshot_url.as_deref()),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(Person {
        id,
        name: new.name.clone(),
        provider_id: new.provider_id.clone(),
        headshot_url: new.headshot_url.clone(),
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

pub async fn insert_persons_batch(
    handle: &crate::write_actor::WriteActorHandle,
    persons: &[NewPerson],
) -> Result<Vec<Person>, ModelError> {
    let mut out = Vec::with_capacity(persons.len());
    for p in persons {
        out.push(insert_person(handle, p).await?);
    }
    Ok(out)
}

pub async fn insert_album(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewAlbum,
) -> Result<Album, ModelError> {
    let id = AlbumId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::Albums,
            vec![
                "id",
                "artist_id",
                "title",
                "year",
                "provider_id",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.artist_id().to_string()),
                SqlValue::text(new.title()),
                SqlValue::opt_integer(new.year()),
                SqlValue::opt_text(new.provider_id()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(Album {
        id,
        artist_id: new.artist_id(),
        title: new.title().to_owned(),
        year: new.year(),
        provider_id: new.provider_id().map(str::to_owned),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

pub async fn tag_genre(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewMediaItemGenre,
) -> Result<MediaItemGenre, ModelError> {
    let id = MediaItemGenreId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::GenreTags,
            vec!["id", "media_item_id", "genre_id", "created_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.media_item_id.to_string()),
                SqlValue::text(new.genre_id.to_string()),
                SqlValue::integer(new.created_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(MediaItemGenre {
        id,
        media_item_id: new.media_item_id.clone(),
        genre_id: new.genre_id.clone(),
        created_at: new.created_at,
    })
}

pub async fn tag_genres_batch(
    handle: &crate::write_actor::WriteActorHandle,
    tags: &[NewMediaItemGenre],
) -> Result<(), ModelError> {
    for t in tags {
        tag_genre(handle, t).await?;
    }
    Ok(())
}

pub async fn untag_genre(
    handle: &crate::write_actor::WriteActorHandle,
    media_item_id: ItemId,
    genre_id: GenreId,
) -> Result<bool, ModelError> {
    handle
        .delete(
            WritePriority::Low,
            TableName::GenreTags,
            vec!["media_item_id", "genre_id"],
            vec![
                SqlValue::text(media_item_id.to_string()),
                SqlValue::text(genre_id.to_string()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
        .map(|n| n > 0)
}

pub async fn credit_as_cast(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewMediaItemCast,
) -> Result<MediaItemCast, ModelError> {
    if let Some(order) = new.billing_order {
        if order < 0 {
            return Err(ModelError::DatabaseError(
                "billing_order must be non-negative".to_string(),
            ));
        }
    }
    let id = MediaItemCastId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::MediaItemCast,
            vec![
                "id",
                "media_item_id",
                "person_id",
                "character_name",
                "billing_order",
                "created_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.media_item_id.to_string()),
                SqlValue::text(new.person_id.to_string()),
                SqlValue::opt_text(new.character_name.as_deref()),
                SqlValue::opt_integer(new.billing_order),
                SqlValue::integer(new.created_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(MediaItemCast {
        id,
        media_item_id: new.media_item_id.clone(),
        person_id: new.person_id.clone(),
        character_name: new.character_name.clone(),
        billing_order: new.billing_order,
        created_at: new.created_at,
    })
}

pub async fn credit_as_cast_batch(
    handle: &crate::write_actor::WriteActorHandle,
    credits: &[NewMediaItemCast],
) -> Result<(), ModelError> {
    for c in credits {
        credit_as_cast(handle, c).await?;
    }
    Ok(())
}

pub async fn credit_as_crew(
    handle: &crate::write_actor::WriteActorHandle,
    new: &NewMediaItemCrew,
) -> Result<MediaItemCrew, ModelError> {
    let id = MediaItemCrewId::new();
    handle
        .insert(
            WritePriority::Low,
            TableName::MediaItemCrew,
            vec!["id", "media_item_id", "person_id", "job", "created_at"],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.media_item_id.to_string()),
                SqlValue::text(new.person_id.to_string()),
                SqlValue::text(&new.job),
                SqlValue::integer(new.created_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(MediaItemCrew {
        id,
        media_item_id: new.media_item_id.clone(),
        person_id: new.person_id.clone(),
        job: new.job.clone(),
        created_at: new.created_at,
    })
}

pub async fn credit_as_crew_batch(
    handle: &crate::write_actor::WriteActorHandle,
    credits: &[NewMediaItemCrew],
) -> Result<(), ModelError> {
    for c in credits {
        credit_as_crew(handle, c).await?;
    }
    Ok(())
}

pub async fn uncredit_cast(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    params: &UncreditCastParams<'_>,
) -> Result<bool, ModelError> {
    let row: Option<(MediaItemCastId,)> = sqlx::query_as(
        "SELECT id FROM media_item_cast \
             WHERE media_item_id = ?1 AND person_id = ?2 \
               AND character_name IS NOT DISTINCT FROM ?3 \
             LIMIT 1",
    )
    .bind(&params.media_item_id)
    .bind(&params.person_id)
    .bind(params.character_name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let Some((id,)) = row else {
        return Ok(false);
    };

    handle
        .delete(
            WritePriority::Low,
            TableName::MediaItemCast,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
        .map(|n| n > 0)
}

pub async fn uncredit_crew(
    handle: &crate::write_actor::WriteActorHandle,
    params: &UncreditCrewParams<'_>,
) -> Result<bool, ModelError> {
    handle
        .delete(
            WritePriority::Low,
            TableName::MediaItemCrew,
            vec!["media_item_id", "person_id", "job"],
            vec![
                SqlValue::text(params.media_item_id.to_string()),
                SqlValue::text(params.person_id.to_string()),
                SqlValue::text(params.job),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
        .map(|n| n > 0)
}

pub async fn link_item_to_season(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    params: &LinkToSeasonParams,
) -> Result<MediaItem, ModelError> {
    tv_season::find_by_id(pool, params.season_id.clone()).await?;
    let now = now_secs();
    handle
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["season_id", "episode_number", "updated_at"],
            vec![
                SqlValue::text(params.season_id.to_string()),
                SqlValue::integer(params.episode_number),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(params.id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    media_item::find_by_id(pool, params.id.clone()).await
}

pub async fn link_item_to_album(
    handle: &crate::write_actor::WriteActorHandle,
    pool: &SqlitePool,
    params: &LinkToAlbumParams,
) -> Result<MediaItem, ModelError> {
    crate::models::album::find_by_id(pool, params.album_id.clone()).await?;
    let now = now_secs();
    handle
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["album_id", "track_number", "updated_at"],
            vec![
                SqlValue::text(params.album_id.to_string()),
                SqlValue::integer(params.track_number),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(params.id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    media_item::find_by_id(pool, params.id.clone()).await
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------
