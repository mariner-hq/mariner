#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Test-only factories for the adapter routes.
//!
//! Compiles only under `cfg(test)`. It is intentionally small: the adapter's
//! tests need a seeded admin, a movie library/item, artwork and resume rows —
//! all built from the canonical `mariner-core` test-utils factories.

use crate::JellyfinState;
use mariner_core::services::ImageService;
use mariner_core::test_support::{seed_library, seed_media_item, seed_playback_state, TestDb};
use mariner_core::{
    ItemId, Library, LibraryType, MediaItem, NewMediaMetadata, PlaybackState, TvShow, UserId,
};
use std::path::Path;

pub(crate) async fn state_with_admin() -> (JellyfinState, String, TestDb) {
    let db = mariner_core::test_support::test_db().await;
    let state = JellyfinState::new(db.pool.clone()).with_write_actor(&db.handle);
    let user = state
        .users
        .register_first_admin("admin", "password", None)
        .await
        .expect("register admin");
    let token = state
        .auth
        .create_session(user.id)
        .await
        .expect("create session");
    (state, token, db)
}

pub(crate) async fn seed_movie_library(db: &TestDb, name: &str, path: &str) -> Library {
    seed_library(&db.handle, name, LibraryType::Movie, path).await
}

pub(crate) async fn seed_tv_library(db: &TestDb, name: &str, path: &str) -> Library {
    seed_library(&db.handle, name, LibraryType::Tv, path).await
}

/// Seed a show with one season and one episode, both with usable metadata.
pub(crate) async fn seed_show_with_episode(db: &TestDb, library: &Library) -> (TvShow, MediaItem) {
    let show =
        mariner_core::test_support::seed_tv_show(&db.handle, &library.id, "Test Show", None).await;
    let season = mariner_core::test_support::seed_tv_season(&db.handle, &show.id, 1).await;
    let episode = mariner_core::test_support::seed_media_item_with(
        &db.handle,
        &library.id,
        "tv/test-show/s01e01.mkv",
        mariner_core::test_support::SeedMediaItemOptions {
            season_id: Some(season.id.clone()),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    let now = mariner_core::test_support::now_secs();
    mariner_core::test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(episode.id.clone())
            .title("Pilot")
            .runtime(Some(42))
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("metadata builder"),
    )
    .await
    .expect("insert metadata");
    (show, episode)
}

pub(crate) async fn seed_item(
    db: &TestDb,
    library: &Library,
    path: &str,
    title: &str,
    rating: Option<&str>,
    runtime_minutes: i64,
) -> MediaItem {
    let item = seed_media_item(&db.handle, &library.id, path).await;
    let now = mariner_core::test_support::now_secs();
    mariner_core::test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title(title)
            .runtime(Some(runtime_minutes))
            .content_rating(rating.map(str::to_owned))
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("metadata builder"),
    )
    .await
    .expect("insert metadata");
    item
}

pub(crate) async fn seed_item_image(db: &TestDb, item_id: &ItemId, kind: &str, url: &str) {
    mariner_core::test_support::seed_item_image(&db.handle, item_id, kind, url).await;
}

pub(crate) fn with_images(state: JellyfinState, db: &TestDb, enabled: bool) -> JellyfinState {
    let cache_dir = db
        .db_path()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("images");
    let images = ImageService::new_for_test(db.pool.clone(), cache_dir, enabled);
    state.with_images(images)
}

async fn admin_id(db: &TestDb) -> UserId {
    mariner_core::models::user::find_by_username(&db.pool, "admin")
        .await
        .expect("admin exists")
        .id
}

pub(crate) async fn seed_progress(
    db: &TestDb,
    item_id: &ItemId,
    position_seconds: f64,
    duration_seconds: f64,
) -> PlaybackState {
    let user_id = admin_id(db).await;
    seed_playback_state(
        &db.handle,
        &db.pool,
        &user_id,
        item_id,
        position_seconds,
        duration_seconds,
    )
    .await
}

pub(crate) async fn progress_for(db: &TestDb, item_id: &ItemId) -> Option<PlaybackState> {
    let user_id = admin_id(db).await;
    mariner_core::models::playback_state::find_by_user_and_item(&db.pool, user_id, item_id.clone())
        .await
        .expect("read playback state")
}

pub(crate) async fn is_favorited(db: &TestDb, item_id: &ItemId) -> bool {
    let user_id = admin_id(db).await;
    mariner_core::models::favorite::is_favorited(&db.pool, user_id, item_id.clone())
        .await
        .expect("read favorite state")
}
