use crate::models::error::ModelError;
use sqlx::SqlitePool;

use super::*;
use crate::models::{LibraryType, NewMediaItem, NewTvSeason, NewTvShow};
use crate::test_support;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand, WritePriority};
use crate::{AlbumId, ItemId, LibraryId, SeasonId, ShowId};
use mariner_types::ContentRestriction;
use mariner_types::ProbedTechnicalInfo;

#[tokio::test]
async fn insert_media_item_linked_to_library() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "TV Shows", LibraryType::Tv, "").await;

    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/tv/s01e01.mkv".to_owned())
            .size(1_500_000_000)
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

    let joined = find_with_library_by_id(&db.pool, item.id)
        .await
        .expect("find media item with library");

    assert_eq!(joined.path, "/tv/s01e01.mkv");
    assert_eq!(joined.library_name, "TV Shows");
    assert_eq!(joined.library_type, "tv");
}

#[tokio::test]
async fn find_probe_needing_filters_by_freshness() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let item = test_support::seed_media_item(&db.handle, &lib.id, "/movies/a.mkv").await;

    // No technical_info row yet → needs probing.
    let needing = find_probe_needing_by_library_id(&db.pool, lib.id.clone())
        .await
        .expect("query probe-needed");
    assert_eq!(needing.len(), 1);

    // Write fresh technical_info through the actor (updated_at = now, matching
    // the item's mtime) → skipped.
    let (tx, rx) = tokio::sync::oneshot::channel();
    db.handle
        .send_low(WriteCommand::ProbeItem {
            item_id: item.id.clone(),
            library_id: lib.id.clone(),
            probed: Box::new(ProbedTechnicalInfo {
                container: Some("mkv".into()),
                video_codec: Some("h264".into()),
                audio_codec: Some("aac".into()),
                resolution_width: Some(1920),
                resolution_height: Some(1080),
                duration_seconds: Some(600.0),
                ..ProbedTechnicalInfo::default()
            }),
            source_mtime: item.mtime,
            source_size: item.size,
            probe_version: mariner_types::PROBE_VERSION,
            reply: tx,
        })
        .await
        .expect("send ProbeItem");
    rx.await.expect("probe reply").expect("probe write");

    let needing = find_probe_needing_by_library_id(&db.pool, lib.id.clone())
        .await
        .expect("query probe-needed");
    assert_eq!(needing.len(), 0, "fresh item must not need probing");

    // Bump the item mtime past the stored updated_at → stale → needs probing.
    let future_mtime = test_support::now_secs() + 1;
    let rows = db
        .handle
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["mtime"],
            vec![SqlValue::integer(future_mtime)],
            vec!["id"],
            vec![SqlValue::text(item.id.to_string())],
        )
        .await
        .expect("bump mtime");
    assert_eq!(rows, 1);

    let needing = find_probe_needing_by_library_id(&db.pool, lib.id)
        .await
        .expect("query probe-needed");
    assert_eq!(needing.len(), 1, "stale item must need probing");
}

/// Probe an item through the write actor; `video_codec` is `None` for audio-only
/// items, which trickplay must never target.
async fn probe_item(
    handle: &WriteActorHandle,
    lib_id: &LibraryId,
    path: &str,
    video_codec: Option<&str>,
) -> crate::models::MediaItem {
    let item = test_support::seed_media_item(handle, lib_id, path).await;
    let (tx, rx) = tokio::sync::oneshot::channel();
    handle
        .send_low(WriteCommand::ProbeItem {
            item_id: item.id.clone(),
            library_id: lib_id.clone(),
            probed: Box::new(ProbedTechnicalInfo {
                container: Some("mkv".into()),
                video_codec: video_codec.map(|c| c.to_owned()),
                audio_codec: Some("aac".into()),
                resolution_width: video_codec.map(|_| 1920),
                resolution_height: video_codec.map(|_| 1080),
                duration_seconds: Some(600.0),
                ..ProbedTechnicalInfo::default()
            }),
            source_mtime: item.mtime,
            source_size: item.size,
            probe_version: mariner_types::PROBE_VERSION,
            reply: tx,
        })
        .await
        .expect("send ProbeItem");
    rx.await.expect("probe reply").expect("probe write");
    item
}

#[tokio::test]
async fn trickplay_pending_query_filters_by_probe_freshness_and_toggle() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    let sprite = || crate::models::trickplay::TrickplaySpriteResult {
        frame_count: 60,
        interval_seconds: 10,
        thumb_width: 320,
        thumb_height: 180,
        tile_columns: 10,
        tile_rows: 6,
        sprite_path: "/data/trickplay/x.jpg".into(),
        manifest_json: "[]".into(),
    };

    // A: probed, no sprite yet → pending.
    let item_a = probe_item(&db.handle, &lib.id, "/movies/a.mkv", Some("h264")).await;
    // B: probed + fresh sprite (source_mtime == mtime) → not pending.
    let item_b = probe_item(&db.handle, &lib.id, "/movies/b.mkv", Some("h264")).await;
    crate::models::trickplay::store_trickplay_data(
        &db.pool,
        &db.handle,
        item_b.id.clone(),
        &sprite(),
        item_b.mtime,
    )
    .await
    .expect("store sprite");
    // C: probed + STALE sprite (older source_mtime) → pending again.
    let item_c = probe_item(&db.handle, &lib.id, "/movies/c.mkv", Some("h264")).await;
    crate::models::trickplay::store_trickplay_data(
        &db.pool,
        &db.handle,
        item_c.id.clone(),
        &sprite(),
        item_c.mtime - 100,
    )
    .await
    .expect("store stale sprite");
    // D: never probed → excluded (generation needs duration).
    let item_d = test_support::seed_media_item(&db.handle, &lib.id, "/movies/d.mkv").await;
    // E: probed but audio-only (music) → excluded — a sprite needs a video
    // stream, so the sweep must never count or attempt it.
    let item_e = probe_item(&db.handle, &lib.id, "/movies/e.mp3", None).await;

    let pending = find_trickplay_pending(&db.pool, None, 100)
        .await
        .expect("query pending");
    let ids: Vec<ItemId> = pending.iter().map(|i| i.id.clone()).collect();
    assert!(
        ids.contains(&item_a.id) && ids.contains(&item_c.id),
        "probed items missing/stale sprites are pending: {ids:?}"
    );
    assert!(
        !ids.contains(&item_b.id) && !ids.contains(&item_d.id) && !ids.contains(&item_e.id),
        "fresh-sprited, unprobed, and audio-only items are excluded: {ids:?}"
    );
    let count = count_trickplay_pending(&db.pool, None)
        .await
        .expect("count pending");
    assert_eq!(count, 2);

    // Library-scoped query returns only this library's items.
    let other = test_support::seed_library(&db.handle, "Other", LibraryType::Movie, "").await;
    let _other_item = probe_item(&db.handle, &other.id, "/movies/f.mkv", Some("h264")).await;
    let scoped = find_trickplay_pending(&db.pool, Some(&lib.id), 100)
        .await
        .expect("scoped query");
    assert_eq!(scoped.len(), 2, "scope excludes the other library");

    // A trickplay-disabled library is excluded even when probed.
    let disabled = test_support::seed_library(&db.handle, "Disabled", LibraryType::Movie, "").await;
    let rows = db
        .handle
        .update(
            WritePriority::Low,
            TableName::Libraries,
            vec!["trickplay_enabled"],
            vec![SqlValue::integer(0)],
            vec!["id"],
            vec![SqlValue::text(disabled.id.to_string())],
        )
        .await
        .expect("disable trickplay");
    assert_eq!(rows, 1);
    let _disabled_item = probe_item(&db.handle, &disabled.id, "/movies/g.mkv", Some("h264")).await;
    let all = count_trickplay_pending(&db.pool, None)
        .await
        .expect("count all");
    assert_eq!(
        all, 3,
        "pending = lib A+C + other-library F; audio-only E and disabled-library G are excluded"
    );
}

#[tokio::test]
async fn duplicate_library_id_path_is_rejected() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;

    let new_item = NewMediaItem::builder()
        .library_id(lib.id)
        .path("/music/track.flac".to_owned())
        .size(50_000_000)
        .mtime(t)
        .season_id(None)
        .episode_number(None)
        .album_id(None)
        .track_number(None)
        .created_at(t)
        .updated_at(t)
        .build()
        .expect("valid NewMediaItem");

    insert(&db.handle, &new_item).await.expect("first insert");

    let err = insert(&db.handle, &new_item)
        .await
        .expect_err("duplicate should be rejected");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("unique") || msg.contains("constraint"),
        "expected unique/constraint error, got: {err}"
    );
}

#[tokio::test]
async fn nonexistent_library_id_is_rejected() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let err = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(LibraryId::new())
            .path("/some/path.mkv".to_owned())
            .size(100_000_000)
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
    .expect_err("should fail FK constraint");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );
}

/// Same path in two libraries yields two independent rows (the UNIQUE constraint
/// is on `(library_id, path)`, not `path`).
#[tokio::test]
async fn same_path_different_libraries_dont_conflict() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib_a = test_support::seed_library(&db.handle, "HD Movies", LibraryType::Movie, "").await;

    let lib_b = test_support::seed_library(&db.handle, "4K Movies", LibraryType::Movie, "").await;

    let item_a = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib_a.id.clone())
            .path("/movies/the_movie.mkv".to_owned())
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
    .expect("insert in library A");

    let item_b = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib_b.id.clone())
            .path("/movies/the_movie.mkv".to_owned())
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
    .expect("insert in library B");

    // Same path in two libraries yields two rows; each library lists only its own.
    // Each item has its own id.
    assert_ne!(
        item_a.id, item_b.id,
        "same path in different libraries should produce distinct rows"
    );

    // Each belongs to the correct library.
    assert_eq!(item_a.library_id, lib_a.id);
    assert_eq!(item_b.library_id, lib_b.id);

    let items_a = find_by_library_id(&db.pool, lib_a.id)
        .await
        .expect("library A items");
    assert_eq!(items_a.len(), 1);
    assert_eq!(items_a[0].id, item_a.id);

    let items_b = find_by_library_id(&db.pool, lib_b.id)
        .await
        .expect("library B items");
    assert_eq!(items_b.len(), 1);
    assert_eq!(items_b[0].id, item_b.id);
}

#[tokio::test]
async fn find_by_id_sad_not_found() {
    let pool = test_support::test_pool().await;

    let err = find_by_id(&pool, ItemId::new())
        .await
        .expect_err("should return MediaItemNotFound");

    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_library_id_returns_items_library() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "Lib For Find", LibraryType::Movie, "").await;

    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/media/find-lib.mp4".to_owned())
            .size(1024)
            .mtime(t)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert item");

    let library_id = find_library_id(&db.pool, item.id)
        .await
        .expect("find_library_id should resolve");
    assert_eq!(library_id, lib.id);
}

#[tokio::test]
async fn find_library_id_missing_item_is_not_found() {
    let pool = test_support::test_pool().await;

    let err = find_library_id(&pool, ItemId::new())
        .await
        .expect_err("missing item must be MediaItemNotFound");
    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_by_path_and_library_happy() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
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

    let found = find_by_path_and_library(&db.pool, "/movies/test.mkv", lib.id.clone())
        .await
        .expect("should find by path and library");

    assert_eq!(found.id, item.id);
    assert_eq!(found.path, "/movies/test.mkv");
    assert_eq!(found.library_id, lib.id);
}

#[tokio::test]
async fn find_by_path_and_library_sad_not_found() {
    let pool = test_support::test_pool().await;

    let err = find_by_path_and_library(&pool, "/nonexistent/path.mkv", LibraryId::new())
        .await
        .expect_err("should return MediaItemNotFound");

    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_by_library_id_happy() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;

    insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/music/a_track.flac".to_owned())
            .size(10_000_000)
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
    .expect("insert first media item");

    insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/music/b_track.flac".to_owned())
            .size(20_000_000)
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
    .expect("insert second media item");

    let items = find_by_library_id(&db.pool, lib.id)
        .await
        .expect("should find items");

    assert_eq!(items.len(), 2);
    // ORDER BY path — a_track before b_track.
    assert_eq!(items[0].path, "/music/a_track.flac");
    assert_eq!(items[1].path, "/music/b_track.flac");
}

#[tokio::test]
async fn find_by_library_id_sad_empty() {
    let db = test_support::test_db().await;

    let lib = test_support::seed_library(&db.handle, "Empty", LibraryType::Movie, "").await;

    let items = find_by_library_id(&db.pool, lib.id)
        .await
        .expect("should return empty vec, not error");

    assert!(items.is_empty());
}

#[tokio::test]
async fn update_happy() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/update_test.mkv".to_owned())
            .size(500_000_000)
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

    let new_size = 600_000_000;
    let new_mtime = t + 3600;

    let updated = update(
        &db.pool,
        &db.handle,
        &UpdateMediaItem {
            id: item.id.clone(),
            path: item.path.clone(),
            size: new_size,
            mtime: new_mtime,
        },
    )
    .await
    .expect("update should succeed");

    assert_eq!(updated.id, item.id);
    assert_eq!(updated.size, new_size);
    assert_eq!(updated.mtime, new_mtime);
    assert!(updated.updated_at >= t, "updated_at should be refreshed");
}

#[tokio::test]
async fn update_sad_not_found() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let err = update(
        &db.pool,
        &db.handle,
        &UpdateMediaItem {
            id: ItemId::new(),
            path: String::new(),
            size: 100,
            mtime: t,
        },
    )
    .await
    .expect_err("should return MediaItemNotFound");

    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

#[tokio::test]
async fn delete_happy() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/delete_me.mkv".to_owned())
            .size(300_000_000)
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

    delete(&db.handle, item.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&db.pool, item.id)
        .await
        .expect_err("item should be gone");

    assert!(
        matches!(&err, ModelError::MediaItemNotFound(_)),
        "expected MediaItemNotFound, got: {err}"
    );
}

#[tokio::test]
async fn delete_sad_nonexistent() {
    let db = test_support::test_db().await;

    // Deleting an id that never existed should still return Ok().
    delete(&db.handle, ItemId::new())
        .await
        .expect("delete of nonexistent id should return Ok");
}

#[tokio::test]
async fn search_by_title_finds_substring_match() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "Search Movies", LibraryType::Movie, "").await;

    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/found.mkv".to_owned())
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
    .expect("insert item");

    test_support::insert_media_metadata(
        &db.handle,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title("Example Title".to_owned())
            .year(Some(2010))
            .runtime(Some(148))
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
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

    let results = search_by_title(
        &db.pool,
        &SearchByTitle {
            query: "example",
            media_type: None,
            offset: 0,
            limit: 20,
        },
        None,
        None,
    )
    .await
    .expect("search");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, item.id);

    let empty = search_by_title(
        &db.pool,
        &SearchByTitle {
            query: "zzzznomatch",
            media_type: None,
            offset: 0,
            limit: 20,
        },
        None,
        None,
    )
    .await
    .expect("search");
    assert!(empty.is_empty());
}

#[tokio::test]
async fn search_by_title_respects_type_filter() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let movie_lib =
        test_support::seed_library(&db.handle, "Filter Movies", LibraryType::Movie, "").await;

    let tv_lib = test_support::seed_library(&db.handle, "Filter TV", LibraryType::Tv, "").await;

    let movie_item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(movie_lib.id)
            .path("/movies/shared_title.mkv".to_owned())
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
    .expect("insert movie item");

    let tv_item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(tv_lib.id)
            .path("/tv/shared_title.mkv".to_owned())
            .size(500_000_000)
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
    .expect("insert tv item");

    test_support::insert_media_metadata(
        &db.handle,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(movie_item.id.clone())
            .title("Shared Title".to_owned())
            .year(Some(2020))
            .runtime(Some(120))
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(None)
            .vote_count(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert movie metadata");

    test_support::insert_media_metadata(
        &db.handle,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(tv_item.id.clone())
            .title("Shared Title".to_owned())
            .year(Some(2021))
            .runtime(Some(45))
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(None)
            .vote_count(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert tv metadata");

    let all = search_by_title(
        &db.pool,
        &SearchByTitle {
            query: "Shared",
            media_type: None,
            offset: 0,
            limit: 20,
        },
        None,
        None,
    )
    .await
    .expect("search all");
    assert_eq!(all.len(), 2);

    let movies = search_by_title(
        &db.pool,
        &SearchByTitle {
            query: "Shared",
            media_type: Some("movie"),
            offset: 0,
            limit: 20,
        },
        None,
        None,
    )
    .await
    .expect("search movies");
    assert_eq!(movies.len(), 1);
    assert_eq!(movies[0].id, movie_item.id);

    let tv = search_by_title(
        &db.pool,
        &SearchByTitle {
            query: "Shared",
            media_type: Some("tv"),
            offset: 0,
            limit: 20,
        },
        None,
        None,
    )
    .await
    .expect("search tv");
    assert_eq!(tv.len(), 1);
    assert_eq!(tv[0].id, tv_item.id);
}

#[tokio::test]
async fn search_by_title_respects_pagination() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib =
        test_support::seed_library(&db.handle, "Paginate Movies", LibraryType::Movie, "").await;

    for (i, title) in ["Page One", "Page Two", "Page Three"].iter().enumerate() {
        let item = insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(format!("/movies/page_{i}.mkv"))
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
        .expect("insert item");

        test_support::insert_media_metadata(
            &db.handle,
            &crate::models::NewMediaMetadata::builder()
                .media_item_id(item.id)
                .title(title.to_string())
                .year(Some(2020 + i as i64))
                .runtime(Some(120))
                .overview(None)
                .poster_url(None)
                .provider_id(None)
                .provider(None)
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
    }

    let page1 = search_by_title(
        &db.pool,
        &SearchByTitle {
            query: "Page",
            media_type: None,
            offset: 0,
            limit: 2,
        },
        None,
        None,
    )
    .await
    .expect("search page1");
    assert_eq!(page1.len(), 2);

    let page2 = search_by_title(
        &db.pool,
        &SearchByTitle {
            query: "Page",
            media_type: None,
            offset: 2,
            limit: 2,
        },
        None,
        None,
    )
    .await
    .expect("search page2");
    assert_eq!(page2.len(), 1);
}

#[tokio::test]
async fn count_search_by_title_returns_correct_total() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "Count Movies", LibraryType::Movie, "").await;

    for (i, title) in ["Count One", "Count Two"].iter().enumerate() {
        let item = insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(format!("/movies/count_{i}.mkv"))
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
        .expect("insert item");

        test_support::insert_media_metadata(
            &db.handle,
            &crate::models::NewMediaMetadata::builder()
                .media_item_id(item.id)
                .title(title.to_string())
                .year(Some(2020))
                .runtime(Some(120))
                .overview(None)
                .poster_url(None)
                .provider_id(None)
                .provider(None)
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
    }

    let count = count_search_by_title(&db.pool, "Count", None, None, None)
        .await
        .expect("count");
    assert_eq!(count, 2);

    let count_no_match = count_search_by_title(&db.pool, "Nonexistent", None, None, None)
        .await
        .expect("count no match");
    assert_eq!(count_no_match, 0);
}

/// Seed an item with the given content rating (None = no rating data) into
/// the library, with metadata title equal to the path stem.
async fn seed_item_with_rating(
    _pool: &SqlitePool,
    handle: &WriteActorHandle,
    lib: &crate::models::Library,
    path: &str,
    rating: Option<&str>,
) -> ItemId {
    let t = test_support::now_secs();
    let item = insert(
        handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path(path.to_owned())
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
    .expect("insert item");

    test_support::insert_media_metadata(
        handle,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title(path.to_owned())
            .year(None)
            .runtime(None)
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(None)
            .vote_count(None)
            .content_rating(rating.map(str::to_owned))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    item.id
}

async fn seed_parental_library(handle: &WriteActorHandle) -> crate::models::Library {
    test_support::seed_library(
        handle,
        &format!("Parental {}", test_support::now_secs()),
        LibraryType::Movie,
        "",
    )
    .await
}

#[tokio::test]
/// The genre-detail count must restrict each branch on its OWN rating column,
/// mirroring the genre list: a show is hidden only when the show's rating exceeds
/// the max, never because one tagged episode is harsher.
async fn genre_browse_count_restricts_shows_and_items_on_their_own_rating() {
    let db = test_support::test_db().await;
    let tv_lib = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
    let movie_lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let genre = test_support::seed_genre(&db.handle, "Drama").await;
    let t = test_support::now_secs();
    let restriction = ContentRestriction::from_max_rating("PG-13");

    // A PG show whose genre-tagged episode carries an R metadata rating. The
    // show's own rating is PG (<= PG-13) so it must count, matching the genre
    // list (which filters shows on `ts.content_rating` only).
    let show = test_support::seed_tv_show(&db.handle, &tv_lib.id, "PG Show", Some("PG")).await;
    let season = test_support::seed_tv_season(&db.handle, &show.id, 1).await;
    let ep = test_support::seed_media_item_with(
        &db.handle,
        &tv_lib.id,
        "/tv/pg_show/s01e01.mkv",
        test_support::SeedMediaItemOptions {
            size: 1_000,
            season_id: Some(season.id.clone()),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    test_support::insert_media_metadata(
        &db.handle,
        &crate::models::media_metadata::NewMediaMetadata::builder()
            .media_item_id(ep.id.clone())
            .title("PG Episode".to_owned())
            .content_rating(Some("R".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("episode metadata"),
    )
    .await
    .expect("insert episode metadata");
    test_support::tag_genre(
        &db.handle,
        &crate::models::genre::NewMediaItemGenre {
            media_item_id: ep.id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag episode");

    // A PG-13 movie and an R movie, both tagged to the genre.
    let ok_movie = test_support::seed_media_item_with(
        &db.handle,
        &movie_lib.id,
        "/movies/ok.mkv",
        test_support::SeedMediaItemOptions::default(),
    )
    .await;
    test_support::insert_media_metadata(
        &db.handle,
        &crate::models::media_metadata::NewMediaMetadata::builder()
            .media_item_id(ok_movie.id.clone())
            .title("OK".to_owned())
            .content_rating(Some("PG".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("ok metadata"),
    )
    .await
    .expect("insert ok metadata");
    test_support::tag_genre(
        &db.handle,
        &crate::models::genre::NewMediaItemGenre {
            media_item_id: ok_movie.id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag ok movie");

    let r_movie = test_support::seed_media_item_with(
        &db.handle,
        &movie_lib.id,
        "/movies/r.mkv",
        test_support::SeedMediaItemOptions::default(),
    )
    .await;
    test_support::insert_media_metadata(
        &db.handle,
        &crate::models::media_metadata::NewMediaMetadata::builder()
            .media_item_id(r_movie.id.clone())
            .title("R Movie".to_owned())
            .content_rating(Some("R".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("r metadata"),
    )
    .await
    .expect("insert r metadata");
    test_support::tag_genre(
        &db.handle,
        &crate::models::genre::NewMediaItemGenre {
            media_item_id: r_movie.id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag r movie");

    let count = crate::models::media_item::count_genre_browse_entries(
        &db.pool,
        genre.id,
        Some(&restriction),
        None,
    )
    .await
    .expect("count");
    // PG show (episode's R metadata is ignored for the show branch) + PG
    // movie count; the R movie is excluded on its own rating.
    assert_eq!(
        count, 2,
        "show counts on ts.content_rating, movie on its own rating"
    );
}

/// Seed a probed item with a fixed size + duration.
async fn seed_probed_item(
    db: &test_support::TestDb,
    lib: &crate::models::Library,
    path: &str,
    size: i64,
    duration: f64,
) -> ItemId {
    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path(path.to_owned())
            .size(size)
            .mtime(test_support::now_secs())
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(test_support::now_secs())
            .updated_at(test_support::now_secs())
            .build()
            .expect("valid item"),
    )
    .await
    .expect("insert item");
    crate::models::technical_info::store_probe_result(
        &db.pool,
        &db.handle,
        item.id.clone(),
        &ProbedTechnicalInfo {
            container: Some("matroska".to_owned()),
            video_codec: Some("h264".to_owned()),
            audio_codec: Some("aac".to_owned()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(duration),
            ..ProbedTechnicalInfo::default()
        },
    )
    .await
    .expect("store probe");
    item.id
}

#[tokio::test]
async fn find_duplicate_groups_groups_same_size_and_duration() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    let a = seed_probed_item(&db, &lib, "/movies/a.mkv", 1_000_000, 120.0).await;
    let b = seed_probed_item(&db, &lib, "/movies/b.mkv", 1_000_000, 120.0).await;
    let c = seed_probed_item(&db, &lib, "/movies/c.mkv", 1_000_000, 120.0).await;
    let d = seed_probed_item(&db, &lib, "/movies/d.mkv", 2_000_000, 90.0).await;
    let _e = seed_probed_item(&db, &lib, "/movies/e.mkv", 3_000_000, 60.0).await;

    let groups = find_duplicate_groups(&db.pool, 100, 20)
        .await
        .expect("query");
    assert_eq!(groups.len(), 1, "only one duplicate group");
    let (group, items) = &groups[0];
    assert_eq!(group.item_count, 3);
    assert_eq!(group.size, 1_000_000);
    assert_eq!(group.duration_seconds, 120.0);
    let ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    assert!(ids.contains(&a));
    assert!(ids.contains(&b));
    assert!(ids.contains(&c));
    assert!(!ids.contains(&d));
}

#[tokio::test]
async fn find_duplicate_groups_caps_groups_and_items() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    // 2 groups (2 items each) with distinct (size, duration).
    seed_probed_item(&db, &lib, "/movies/g1a.mkv", 1_000_000, 100.0).await;
    seed_probed_item(&db, &lib, "/movies/g1b.mkv", 1_000_000, 100.0).await;
    seed_probed_item(&db, &lib, "/movies/g2a.mkv", 2_000_000, 200.0).await;
    seed_probed_item(&db, &lib, "/movies/g2b.mkv", 2_000_000, 200.0).await;

    let groups = find_duplicate_groups(&db.pool, 1, 20)
        .await
        .expect("capped");
    assert_eq!(groups.len(), 1, "group cap applies");

    let groups = find_duplicate_groups(&db.pool, 100, 1)
        .await
        .expect("capped");
    for (_, items) in &groups {
        assert!(items.len() <= 1, "item cap applies");
    }
}

#[tokio::test]
async fn size_duration_tier_ignores_enriched_items() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    // Unenriched pair sharing size+duration → grouped.
    let a = seed_probed_item(&db, &lib, "/movies/a.mkv", 1_000_000, 120.0).await;
    let b = seed_probed_item(&db, &lib, "/movies/b.mkv", 1_000_000, 120.0).await;

    // Enriched pair sharing the SAME size+duration but distinct identities →
    // must NOT be pulled into the unenriched group's member list.
    let c = seed_probed_item(&db, &lib, "/movies/c.mkv", 1_000_000, 120.0).await;
    let d = seed_probed_item(&db, &lib, "/movies/d.mkv", 1_000_000, 120.0).await;
    for (item_id, provider_id) in [(&c, "700"), (&d, "701")] {
        test_support::seed_media_metadata_with(
            &db.handle,
            item_id,
            "Enriched",
            test_support::SeedMediaMetadata {
                provider: Some("tmdb".to_owned()),
                provider_id: Some(provider_id.to_owned()),
                ..Default::default()
            },
        )
        .await;
    }

    let groups = find_duplicate_groups(&db.pool, 100, 20)
        .await
        .expect("query");
    assert_eq!(groups.len(), 1, "only the unenriched pair groups");
    let (group, members) = &groups[0];
    assert_eq!(group.item_count, 2, "the enriched pair is not a member");
    let ids: Vec<ItemId> = members.iter().map(|item| item.id.clone()).collect();
    assert!(ids.contains(&a) && ids.contains(&b));
    assert!(!ids.contains(&c) && !ids.contains(&d));
}

#[tokio::test]
async fn find_group_member_ids_round_trips_size_duration_key() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    // A duration whose shortest float representation exceeds SQLite's REAL→TEXT
    // precision — parsing the key back to f64 would miss these members.
    let a = seed_probed_item(&db, &lib, "/movies/a.mkv", 999, 12345.6789012346).await;
    let b = seed_probed_item(&db, &lib, "/movies/b.mkv", 999, 12345.6789012346).await;

    let groups = find_duplicate_groups(&db.pool, 100, 20)
        .await
        .expect("query");
    assert_eq!(groups.len(), 1);
    let key = groups[0].0.group_key.clone();

    let members = find_group_member_ids(&db.pool, &key, 100)
        .await
        .expect("members");
    assert_eq!(members.len(), 2, "both members resolve from the key");
    assert!(members.contains(&a) && members.contains(&b));
}

#[tokio::test]
async fn find_duplicate_groups_prefers_provider_identity() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    // Same provider match, different sizes — identity groups them anyway.
    let a = test_support::seed_media_item(&db.handle, &lib.id, "/movies/a.mkv").await;
    let b = test_support::seed_media_item(&db.handle, &lib.id, "/movies/b.mkv").await;
    for item in [&a, &b] {
        test_support::seed_media_metadata_with(
            &db.handle,
            &item.id,
            "Same Movie",
            test_support::SeedMediaMetadata {
                provider: Some("tmdb".to_owned()),
                provider_id: Some("603".to_owned()),
                ..Default::default()
            },
        )
        .await;
    }

    let groups = find_duplicate_groups(&db.pool, 100, 20)
        .await
        .expect("query");
    assert_eq!(groups.len(), 1);
    let (group, items) = &groups[0];
    assert_eq!(group.reason, "identity");
    assert_eq!(group.group_key, "identity:tmdb:603");
    assert_eq!(items.len(), 2);

    // A persisted resolution excludes the group via the anti-join.
    crate::models::duplicate_resolution::upsert(
        &db.handle,
        &crate::models::DuplicateResolution {
            id: crate::DuplicateResolutionId::new(),
            group_key: "identity:tmdb:603".to_owned(),
            action: "acknowledge".to_owned(),
            resolved_by: None,
            resolved_at: test_support::now_secs(),
        },
    )
    .await
    .expect("upsert resolution");

    let excluded = find_duplicate_groups(&db.pool, 100, 20)
        .await
        .expect("query");
    assert!(excluded.is_empty());
}

#[tokio::test]
async fn find_missing_and_needs_review_feed_the_health_check() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    let present = seed_probed_item(&db, &lib, "/movies/present.mkv", 1, 1.0).await;
    let missing = seed_probed_item(&db, &lib, "/movies/gone.mkv", 1, 1.0).await;
    mark_missing(
        &db.pool,
        &db.handle,
        missing.clone(),
        test_support::now_secs(),
    )
    .await
    .expect("mark missing");

    // needs_review via a flagged metadata row.
    test_support::seed_media_metadata(&db.handle, &present, "Needs Review").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["needs_review"],
            vec![SqlValue::integer(1)],
            vec!["media_item_id"],
            vec![SqlValue::text(present.to_string())],
        )
        .await
        .expect("flag needs_review");

    let missing_rows = find_missing(&db.pool, 50).await.expect("missing");
    assert_eq!(missing_rows.len(), 1);
    assert_eq!(missing_rows[0].id, missing);

    let review_rows = find_needs_review(&db.pool, 50).await.expect("review");
    assert_eq!(review_rows.len(), 1);
    assert_eq!(review_rows[0].id, present);
}

#[tokio::test]
async fn find_fallback_metadata_finds_filename_title_fallback_rows() {
    // A failed enrichment leaves a `media_metadata` row with `provider =
    // 'fallback'`; the health check must surface it (and count it) so admins
    // can re-match it manually.
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    let fallback_item = seed_probed_item(&db, &lib, "/movies/stuck.mkv", 1, 1.0).await;
    test_support::seed_media_metadata(&db.handle, &fallback_item, "Stuck (2010)").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["provider"],
            vec![SqlValue::text("fallback")],
            vec!["media_item_id"],
            vec![SqlValue::text(fallback_item.to_string())],
        )
        .await
        .expect("mark fallback provider");

    // A properly-enriched item must NOT show up.
    let enriched = seed_probed_item(&db, &lib, "/movies/good.mkv", 1, 1.0).await;
    test_support::seed_media_metadata(&db.handle, &enriched, "Good (2020)").await;

    // An AMBIGUOUS item (fallback row + needs_review) belongs to the
    // needs-review bucket only — the fallback bucket excludes it so the same
    // item isn't listed (and counted) in two health sections.
    let ambiguous = seed_probed_item(&db, &lib, "/movies/ambiguous.mkv", 1, 1.0).await;
    test_support::seed_media_metadata(&db.handle, &ambiguous, "Ambiguous (2001)").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["provider", "needs_review"],
            vec![SqlValue::text("fallback"), SqlValue::integer(1)],
            vec!["media_item_id"],
            vec![SqlValue::text(ambiguous.to_string())],
        )
        .await
        .expect("mark ambiguous row");

    let rows = find_fallback_metadata(&db.pool, 50)
        .await
        .expect("fallback rows");
    assert_eq!(rows.len(), 1, "only the plain fallback item is surfaced");
    assert_eq!(rows[0].id, fallback_item);
    assert_eq!(rows[0].title.as_deref(), Some("Stuck (2010)"));

    let count = crate::models::media_metadata::count_fallback_metadata(&db.pool)
        .await
        .expect("count");
    assert_eq!(count, 1, "fallback count matches the row list");

    // The ambiguous item lands exactly once — in the needs-review bucket.
    let review_rows = find_needs_review(&db.pool, 50).await.expect("review rows");
    assert_eq!(review_rows.len(), 1);
    assert_eq!(review_rows[0].id, ambiguous);
}

#[tokio::test]
async fn restriction_filter_applies_to_search_and_count() {
    let db = test_support::test_db().await;
    let lib = seed_parental_library(&db.handle).await;

    // Same title, different ratings — search matches both, the filter hides one.
    let allowed =
        seed_item_with_rating(&db.pool, &db.handle, &lib, "/movies/duel_a.mkv", Some("G")).await;
    let restricted =
        seed_item_with_rating(&db.pool, &db.handle, &lib, "/movies/duel_b.mkv", Some("R")).await;

    let restriction = ContentRestriction::from_max_rating("PG-13");
    let params = SearchByTitle {
        query: "duel",
        media_type: None,
        offset: 0,
        limit: 20,
    };
    let items = search_by_title(&db.pool, &params, Some(&restriction), None)
        .await
        .expect("search");
    let ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
    assert!(ids.contains(&allowed));
    assert!(
        !ids.contains(&restricted),
        "restricted item must be absent from search results: {ids:?}"
    );

    let count = count_search_by_title(&db.pool, "duel", None, Some(&restriction), None)
        .await
        .expect("count");
    assert_eq!(count, 1);
}

#[tokio::test]
async fn restriction_filter_applies_to_show_and_season_items() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "TV Parental", LibraryType::Tv, "").await;

    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib.id.clone(),
            title: "Parental Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let season = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    async fn seed_episode(
        handle: &WriteActorHandle,
        lib_id: LibraryId,
        season_id: crate::SeasonId,
        t: i64,
        path: &str,
        number: i64,
    ) -> crate::models::MediaItem {
        insert(
            handle,
            &NewMediaItem::builder()
                .library_id(lib_id)
                .path(path.to_owned())
                .size(1024)
                .mtime(t)
                .season_id(Some(season_id))
                .episode_number(Some(number))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert episode")
    }
    let e1 = seed_episode(
        &db.handle,
        lib.id.clone(),
        season.id.clone(),
        t,
        "/tv/show/s01e01.mkv",
        1,
    )
    .await;
    let e2 = seed_episode(
        &db.handle,
        lib.id,
        season.id.clone(),
        t,
        "/tv/show/s01e02.mkv",
        2,
    )
    .await;

    test_support::insert_media_metadata(
        &db.handle,
        &crate::models::NewMediaMetadata::builder()
            .media_item_id(e2.id.clone())
            .title("S01E02".to_owned())
            .content_rating(Some("TV-MA".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    let restriction = ContentRestriction::from_max_rating("PG-13");

    let show_items = find_by_show_id_paginated(
        &db.pool,
        &FindByShowIdPaginated {
            show_id: show.id.clone(),
            offset: 0,
            limit: 20,
        },
        Some(&restriction),
    )
    .await
    .expect("show items");
    let ids: Vec<ItemId> = show_items.iter().map(|i| i.id.clone()).collect();
    assert!(ids.contains(&e1.id));
    assert!(
        !ids.contains(&e2.id),
        "TV-MA episode must be excluded from the show listing: {ids:?}"
    );

    let count = count_by_show_id(&db.pool, show.id, Some(&restriction))
        .await
        .expect("show count");
    assert_eq!(count, 1);

    let season_items = find_by_season_id_paginated(
        &db.pool,
        &FindBySeasonIdPaginated {
            season_id: season.id.clone(),
            offset: 0,
            limit: 20,
        },
        Some(&restriction),
    )
    .await
    .expect("season items");
    assert_eq!(season_items.len(), 1);
}

/// Pre-seeded TV hierarchy -- holds a library, show, and season ready for use.
struct TvTestContext {
    library_id: LibraryId,
    show_id: ShowId,
    season_id: SeasonId,
    t: i64,
}

/// Pre-seeded TV hierarchy -- holds a library, show, and season ready for use.
async fn seed_tv_hierarchy(_pool: &SqlitePool, handle: &WriteActorHandle) -> TvTestContext {
    let t = test_support::now_secs();
    let lib = test_support::seed_library(handle, "TV Tests", LibraryType::Tv, "").await;

    let show = test_support::insert_tv_show(
        handle,
        &NewTvShow {
            library_id: lib.id.clone(),
            title: "Test Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed show");

    let season = test_support::insert_tv_season(
        handle,
        &NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed season");

    TvTestContext {
        library_id: lib.id,
        show_id: show.id,
        season_id: season.id,
        t,
    }
}

#[tokio::test]
async fn link_to_season_sets_season_id_and_episode_number() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;

    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e03.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert media item");

    // Before linking, both fields are NULL.
    assert!(item.season_id.is_none());
    assert!(item.episode_number.is_none());

    let linked = test_support::link_item_to_season(
        &db.handle,
        &db.pool,
        &LinkToSeasonParams {
            id: item.id.clone(),
            season_id: ctx.season_id.clone(),
            episode_number: 3,
        },
    )
    .await
    .expect("link_to_season");

    assert_eq!(linked.id, item.id);
    assert_eq!(linked.season_id, Some(ctx.season_id));
    assert_eq!(linked.episode_number, Some(3));
    // Other fields are unchanged.
    assert_eq!(linked.path, "/tv/test_show/s01e03.mkv");
    assert_eq!(linked.size, 500_000_000);
}

#[tokio::test]
async fn link_to_season_nonexistent_item_returns_not_found() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;
    let missing = ItemId::new();

    let err = test_support::link_item_to_season(
        &db.handle,
        &db.pool,
        &LinkToSeasonParams {
            id: missing.clone(),
            season_id: ctx.season_id,
            episode_number: 1,
        },
    )
    .await
    .expect_err("should fail");
    assert!(
        matches!(&err, ModelError::MediaItemNotFound(id) if id == missing.as_str()),
        "expected MediaItemNotFound, got: {err}"
    );
}

#[tokio::test]
async fn duplicate_season_episode_is_rejected() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;

    let episode_a = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e05.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(ctx.season_id.clone()))
            .episode_number(Some(5))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode A");

    // Attempt to link episode B to the same (season_id, episode_number).
    // Should fail with a UNIQUE constraint violation on the partial index.
    let episode_b = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e05_alt.mkv".to_owned())
            .size(600_000_000)
            .mtime(ctx.t)
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode B");

    // Use link_to_season (same as what the enrichment pipeline will use).
    let err = test_support::link_item_to_season(
        &db.handle,
        &db.pool,
        &LinkToSeasonParams {
            id: episode_b.id,
            season_id: ctx.season_id.clone(),
            episode_number: 5,
        },
    )
    .await
    .expect_err("duplicate season+episode should be rejected");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("unique") || msg.contains("constraint"),
        "expected UNIQUE constraint violation, got: {err}"
    );

    // Episode A is still intact.
    let found = find_by_id(&db.pool, episode_a.id).await.expect("episode A");
    assert_eq!(found.season_id, Some(ctx.season_id));
    assert_eq!(found.episode_number, Some(5));
}

#[tokio::test]
async fn movie_round_trips_with_null_season_id() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/example_title.mkv".to_owned())
            .size(2_000_000_000)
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
    .expect("insert movie");

    // After insert, season fields are NULL.
    assert!(item.season_id.is_none(), "movie should have no season_id");
    assert!(
        item.episode_number.is_none(),
        "movie should have no episode_number"
    );

    let found = find_by_id(&db.pool, item.id.clone())
        .await
        .expect("find_by_id");
    assert!(found.season_id.is_none());
    assert!(found.episode_number.is_none());

    let joined = find_with_library_by_id(&db.pool, item.id)
        .await
        .expect("find_with_library_by_id");
    assert!(joined.season_id.is_none());
    assert!(joined.episode_number.is_none());
    assert_eq!(joined.library_name, "Movies");
    assert_eq!(joined.library_type, "movie");
}

#[tokio::test]
async fn find_by_season_id_returns_episodes_ordered() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;

    // Insert episode 2 first, then episode 1.
    let _e2 = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e02.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(ctx.season_id.clone()))
            .episode_number(Some(2))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode 2");

    let _e1 = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e01.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(ctx.season_id.clone()))
            .episode_number(Some(1))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode 1");

    let episodes = find_by_season_id(&db.pool, ctx.season_id)
        .await
        .expect("find_by_season_id");
    assert_eq!(episodes.len(), 2);
    assert_eq!(episodes[0].episode_number, Some(1));
    assert_eq!(episodes[1].episode_number, Some(2));
}

#[tokio::test]
async fn find_by_show_id_returns_episodes_across_seasons() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;

    let season2 = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: ctx.show_id.clone(),
            season_number: 2,
            provider_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert season 2");

    let _e_s1e5 = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s01e05.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(ctx.season_id.clone()))
            .episode_number(Some(5))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert s01e05");

    let _e_s2e1 = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(ctx.library_id.clone())
            .path("/tv/test_show/s02e01.mkv".to_owned())
            .size(500_000_000)
            .mtime(ctx.t)
            .season_id(Some(season2.id.clone()))
            .episode_number(Some(1))
            .album_id(None)
            .track_number(None)
            .created_at(ctx.t)
            .updated_at(ctx.t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert s02e01");

    let episodes = find_by_show_id(&db.pool, ctx.show_id.clone())
        .await
        .expect("find_by_show_id");

    // Ordered by season_number, then episode_number: s01e05, then s02e01.
    assert_eq!(episodes.len(), 2);
    assert_eq!(episodes[0].season_id, Some(ctx.season_id));
    assert_eq!(episodes[0].episode_number, Some(5));
    assert_eq!(episodes[1].season_id, Some(season2.id));
    assert_eq!(episodes[1].episode_number, Some(1));
}

/// Helper: insert an episode linked directly to a season (episode_number
/// set at insert time, like the enrichment pipeline leaves them).
async fn insert_episode(
    handle: &WriteActorHandle,
    library_id: LibraryId,
    season_id: SeasonId,
    episode_number: i64,
    t: i64,
) -> crate::ItemId {
    insert(
        handle,
        &NewMediaItem::builder()
            .library_id(library_id)
            // season id in the path keeps rows unique across seasons
            // (UNIQUE(library_id, path)).
            .path(format!(
                "/tv/test_show/s{}e{episode_number:02}.mkv",
                season_id
            ))
            .size(500_000_000)
            .mtime(t)
            .season_id(Some(season_id))
            .episode_number(Some(episode_number))
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert episode")
    .id
}

#[tokio::test]
async fn find_next_after_episode_returns_next_episode_in_same_season() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;

    insert_episode(
        &db.handle,
        ctx.library_id.clone(),
        ctx.season_id.clone(),
        1,
        ctx.t,
    )
    .await;
    let _e2 = insert_episode(
        &db.handle,
        ctx.library_id.clone(),
        ctx.season_id.clone(),
        2,
        ctx.t,
    )
    .await;
    insert_episode(&db.handle, ctx.library_id, ctx.season_id.clone(), 3, ctx.t).await;

    // After s01e02: the next episode in the same season is s01e03.
    let next = find_next_after_episode(
        &db.pool,
        &NextEpisodeParams {
            show_id: ctx.show_id,
            season_number: 1,
            episode_number: 2,
        },
    )
    .await
    .expect("find_next_after_episode")
    .expect("a next episode exists");

    assert_eq!(next.season_id, Some(ctx.season_id));
    assert_eq!(next.episode_number, Some(3));
}

#[tokio::test]
async fn find_next_after_episode_falls_back_to_next_season() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;

    let season2 = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: ctx.show_id.clone(),
            season_number: 2,
            provider_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert season 2");

    // s01e01 is the only episode of season 1; season 2 has s02e01 and s02e02.
    insert_episode(
        &db.handle,
        ctx.library_id.clone(),
        ctx.season_id.clone(),
        1,
        ctx.t,
    )
    .await;
    let _s2e1 = insert_episode(
        &db.handle,
        ctx.library_id.clone(),
        season2.id.clone(),
        1,
        ctx.t,
    )
    .await;
    insert_episode(&db.handle, ctx.library_id, season2.id.clone(), 2, ctx.t).await;

    // After s01e01: season 1 has nothing left, so next is s02e01.
    let next = find_next_after_episode(
        &db.pool,
        &NextEpisodeParams {
            show_id: ctx.show_id,
            season_number: 1,
            episode_number: 1,
        },
    )
    .await
    .expect("find_next_after_episode")
    .expect("a next episode exists");

    assert_eq!(next.season_id, Some(season2.id));
    assert_eq!(next.episode_number, Some(1));
}

#[tokio::test]
async fn find_next_after_episode_returns_none_after_last_episode() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;

    insert_episode(
        &db.handle,
        ctx.library_id.clone(),
        ctx.season_id.clone(),
        1,
        ctx.t,
    )
    .await;
    insert_episode(&db.handle, ctx.library_id, ctx.season_id, 2, ctx.t).await;

    // s01e02 is the last episode of the show — nothing follows.
    let next = find_next_after_episode(
        &db.pool,
        &NextEpisodeParams {
            show_id: ctx.show_id,
            season_number: 1,
            episode_number: 2,
        },
    )
    .await
    .expect("find_next_after_episode");
    assert!(next.is_none(), "last episode has no next up");
}

#[tokio::test]
async fn find_next_after_episode_ignores_other_shows() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;

    // A second, unrelated show with its own season 1 episode 1.
    let other_show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: ctx.library_id.clone(),
            title: "Other Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert other show");
    let other_season = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: other_show.id,
            season_number: 1,
            provider_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert other season");
    insert_episode(&db.handle, ctx.library_id, other_season.id, 1, ctx.t).await;

    // The original show has no episodes — next-up must not leak across shows.
    let next = find_next_after_episode(
        &db.pool,
        &NextEpisodeParams {
            show_id: ctx.show_id,
            season_number: 1,
            episode_number: 1,
        },
    )
    .await
    .expect("find_next_after_episode");
    assert!(next.is_none(), "other shows' episodes must not be returned");
}

#[tokio::test]
async fn link_to_album_nonexistent_album_returns_album_not_found() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let missing_album = AlbumId::new();

    let err = test_support::link_item_to_album(
        &db.handle,
        &pool,
        &LinkToAlbumParams {
            id: ItemId::new(),
            album_id: missing_album.clone(),
            track_number: 1,
        },
    )
    .await
    .expect_err("should fail");

    assert!(
        matches!(&err, ModelError::AlbumNotFound(id) if id == missing_album.as_str()),
        "expected AlbumNotFound, got: {err}"
    );
}

#[tokio::test]
async fn insert_media_item_with_album_id_and_track_number_round_trips() {
    let db = test_support::test_db().await;
    let t = test_support::now_secs();

    let artist = test_support::insert_artist(
        &db.handle,
        &crate::models::NewArtist::builder()
            .name("Daft Punk")
            .provider_id(None)
            .provider(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewArtist"),
    )
    .await
    .expect("insert artist");

    let album = test_support::insert_album(
        &db.handle,
        &crate::models::NewAlbum::builder()
            .artist_id(artist.id)
            .title("Discovery")
            .year(Some(2001))
            .provider_id(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewAlbum"),
    )
    .await
    .expect("insert album");

    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;

    let item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path("/music/discovery/01_one_more_time.flac".to_owned())
            .size(50_000_000)
            .mtime(t)
            .season_id(None)
            .episode_number(None)
            .album_id(Some(album.id.clone()))
            .track_number(Some(1))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert media item");

    assert_eq!(item.album_id, Some(album.id.clone()));
    assert_eq!(item.track_number, Some(1));

    let found = find_by_id(&db.pool, item.id).await.expect("find_by_id");
    assert_eq!(found.album_id, Some(album.id));
    assert_eq!(found.track_number, Some(1));

    // A movie item in a different library should still have NULL album fields.
    let movie_lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

    let movie_item = insert(
        &db.handle,
        &NewMediaItem::builder()
            .library_id(movie_lib.id)
            .path("/movies/example_title.mkv".to_owned())
            .size(2_000_000_000)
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
    .expect("insert movie item");

    assert_eq!(movie_item.album_id, None);
    assert_eq!(movie_item.track_number, None);
}

#[test]
fn new_media_item_builder_builds_valid_item() {
    let t = test_support::now_secs();
    let library_id = LibraryId::new();
    let season_id = SeasonId::new();
    let album_id = AlbumId::new();
    let item = NewMediaItem::builder()
        .library_id(library_id.clone())
        .path("/movies/example_title.mkv")
        .size(1_000_000_000)
        .mtime(t)
        .season_id(Some(season_id.clone()))
        .episode_number(Some(3))
        .album_id(Some(album_id.clone()))
        .track_number(Some(2))
        .created_at(t)
        .updated_at(t)
        .build()
        .expect("valid item");

    assert_eq!(item.library_id(), library_id);
    assert_eq!(item.path(), "/movies/example_title.mkv");
    assert_eq!(item.size(), 1_000_000_000);
    assert_eq!(item.mtime(), t);
    assert_eq!(item.season_id(), Some(season_id));
    assert_eq!(item.episode_number(), Some(3));
    assert_eq!(item.album_id(), Some(album_id));
    assert_eq!(item.track_number(), Some(2));
    assert_eq!(item.created_at(), t);
    assert_eq!(item.updated_at(), t);
}

#[test]
fn new_media_item_builder_rejects_empty_path() {
    let t = test_support::now_secs();
    let err = NewMediaItem::builder()
        .library_id(LibraryId::new())
        .path("")
        .size(1)
        .mtime(t)
        .created_at(t)
        .updated_at(t)
        .build()
        .expect_err("empty path must be rejected");
    assert!(matches!(err, ModelError::InvalidModel(_)));
}

#[test]
fn new_media_item_builder_requires_non_optional_fields() {
    let t = test_support::now_secs();
    let err = NewMediaItem::builder()
        .path("/movies/x.mkv")
        .size(1)
        .mtime(t)
        .created_at(t)
        .updated_at(t)
        .build()
        .expect_err("missing library_id must be rejected");
    assert!(matches!(err, ModelError::InvalidModel(_)));
}

/// `find_enrichable_by_show_id` returns only the show's present episodes still
/// needing enrichment: no metadata row, a bare fallback title, or a
/// `needs_review` flag. Enriched episodes, missing (`missing_since`) episodes,
/// and episodes of a sibling show are all excluded.
#[tokio::test]
async fn find_enrichable_by_show_id_returns_only_incomplete_present_episodes_of_the_show() {
    let db = test_support::test_db().await;
    let ctx = seed_tv_hierarchy(&db.pool, &db.handle).await;

    // A sibling show + season in the same library to prove scoping.
    let sibling_show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: ctx.library_id.clone(),
            title: "Sibling Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert sibling show");
    let sibling_season = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: sibling_show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: ctx.t,
            updated_at: ctx.t,
        },
    )
    .await
    .expect("insert sibling season");

    async fn seed_episode(
        handle: &WriteActorHandle,
        library_id: &LibraryId,
        season_id: &SeasonId,
        path: &str,
        episode_number: i64,
        t: i64,
    ) -> MediaItem {
        insert(
            handle,
            &NewMediaItem::builder()
                .library_id(library_id.clone())
                .path(path.to_owned())
                .size(500_000_000)
                .mtime(t)
                .season_id(Some(season_id.clone()))
                .episode_number(Some(episode_number))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert episode")
    }

    // Incomplete in distinct ways (the three trigger cases).
    let no_meta = seed_episode(
        &db.handle,
        &ctx.library_id,
        &ctx.season_id,
        "/tv/a/s01e01.mkv",
        1,
        ctx.t,
    )
    .await;
    let fallback = seed_episode(
        &db.handle,
        &ctx.library_id,
        &ctx.season_id,
        "/tv/b/s01e02.mkv",
        2,
        ctx.t,
    )
    .await;
    test_support::seed_media_metadata(&db.handle, &fallback.id, "Fallback Title").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["provider"],
            vec![SqlValue::text("fallback")],
            vec!["media_item_id"],
            vec![SqlValue::text(fallback.id.to_string())],
        )
        .await
        .expect("mark fallback");
    let review = seed_episode(
        &db.handle,
        &ctx.library_id,
        &ctx.season_id,
        "/tv/c/s01e03.mkv",
        3,
        ctx.t,
    )
    .await;
    test_support::seed_media_metadata(&db.handle, &review.id, "Review Me").await;
    db.handle
        .update(
            WritePriority::Low,
            TableName::MediaMetadata,
            vec!["needs_review"],
            vec![SqlValue::integer(1)],
            vec!["media_item_id"],
            vec![SqlValue::text(review.id.to_string())],
        )
        .await
        .expect("flag needs_review");

    // A complete episode (provider row, no review flag) — must be excluded.
    let enriched = seed_episode(
        &db.handle,
        &ctx.library_id,
        &ctx.season_id,
        "/tv/d/s01e04.mkv",
        4,
        ctx.t,
    )
    .await;
    test_support::seed_media_metadata(&db.handle, &enriched.id, "Enriched").await;

    // A missing (unavailable) episode — must be excluded even with no metadata.
    let missing = seed_episode(
        &db.handle,
        &ctx.library_id,
        &ctx.season_id,
        "/tv/e/s01e05.mkv",
        5,
        ctx.t,
    )
    .await;
    mark_missing(
        &db.pool,
        &db.handle,
        missing.id.clone(),
        test_support::now_secs(),
    )
    .await
    .expect("mark missing");

    // A sibling show's incomplete episode — must be excluded (scoped to show).
    let _sibling_ep = seed_episode(
        &db.handle,
        &ctx.library_id,
        &sibling_season.id,
        "/tv/sibling/s01e01.mkv",
        1,
        ctx.t,
    )
    .await;

    let enrichable = find_enrichable_by_show_id(&db.pool, ctx.show_id.clone())
        .await
        .expect("find_enrichable_by_show_id");

    let mut ids: Vec<String> = enrichable.iter().map(|i| i.id.to_string()).collect();
    ids.sort();
    let mut expected = vec![
        no_meta.id.to_string(),
        fallback.id.to_string(),
        review.id.to_string(),
    ];
    expected.sort();
    assert_eq!(
        ids, expected,
        "only the show's present missing/fallback/needs-review episodes"
    );
}

#[tokio::test]
async fn probe_candidate_count_and_page_match_retry_budget() {
    use crate::models::probe_state::record_probe_failure;

    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let now = test_support::now_secs();
    let t = test_support::now_secs();
    let items: Vec<NewMediaItem> = (0..5)
        .map(|i| {
            NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(format!("/movies/page_{i:02}.mkv"))
                .size(100 + i)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("item")
        })
        .collect();
    let inserted = insert_batch(&db.handle, &items).await.expect("insert");

    // One terminal failure (spent budget), one in backoff, one failed on an
    // older file version (so replaceable) and two never probed.
    for _ in 0..3 {
        record_probe_failure(
            &db.pool,
            &db.handle,
            inserted[0].id.clone(),
            t,
            100,
            mariner_types::PROBE_VERSION,
            "corrupt",
        )
        .await
        .expect("terminal");
    }
    record_probe_failure(
        &db.pool,
        &db.handle,
        inserted[1].id.clone(),
        t,
        101,
        mariner_types::PROBE_VERSION,
        "corrupt",
    )
    .await
    .expect("backoff");
    record_probe_failure(
        &db.pool,
        &db.handle,
        inserted[2].id.clone(),
        t,
        102,
        mariner_types::PROBE_VERSION,
        "corrupt",
    )
    .await
    .expect("stale failure");
    update_size_mtime(
        &db.pool,
        &db.handle,
        &UpdateSizeMtime {
            id: inserted[2].id.clone(),
            size: 999,
            mtime: t + 1,
        },
    )
    .await
    .expect("replace file");

    let filter = ProbeCandidateFilter {
        library_id: lib.id.clone(),
        probe_version: mariner_types::PROBE_VERSION,
        now,
        max_attempts: 3,
        backoff_base_seconds: 3_600,
        backoff_cap_seconds: 86_400,
    };
    let count = count_probe_needing_by_library_id(&db.pool, &filter)
        .await
        .expect("count");
    assert_eq!(count, 3, "terminal and backoff failures are excluded");

    let mut seen = Vec::new();
    let mut after: Option<(String, String)> = None;
    loop {
        let page = find_probe_needing_page_by_library_id(
            &db.pool,
            &filter,
            after
                .as_ref()
                .map(|(path, id)| (path.as_str(), id.as_str())),
            1,
        )
        .await
        .expect("page");
        if page.is_empty() {
            break;
        }
        for item in &page {
            seen.push(item.id.clone());
        }
        let last = page.last().expect("non-empty page");
        after = Some((last.path.clone(), last.id.to_string()));
    }
    assert_eq!(seen.len(), count as usize, "pages sum to the count");
    let unique: std::collections::HashSet<_> = seen.iter().collect();
    assert_eq!(unique.len(), seen.len(), "keyset pages never duplicate");
    assert!(!seen.contains(&inserted[0].id), "terminal item excluded");
    assert!(!seen.contains(&inserted[1].id), "backoff item excluded");
    assert!(seen.contains(&inserted[2].id), "changed file re-armed");
    assert!(seen.contains(&inserted[3].id));
    assert!(seen.contains(&inserted[4].id));
}

#[tokio::test]
async fn count_by_show_ids_batches_episode_counts_per_show() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "TV Counts", LibraryType::Tv, "").await;
    let show_one = test_support::seed_tv_show(&db.handle, &lib.id, "Show One", None).await;
    let show_two = test_support::seed_tv_show(&db.handle, &lib.id, "Show Two", None).await;
    let season_one = test_support::seed_tv_season(&db.handle, &show_one.id, 1).await;
    let season_two = test_support::seed_tv_season(&db.handle, &show_two.id, 1).await;

    for (season, path) in [
        (&season_one, "/tv/show-one/s01e01.mkv"),
        (&season_one, "/tv/show-one/s01e02.mkv"),
        (&season_two, "/tv/show-two/s01e01.mkv"),
    ] {
        test_support::seed_media_item_with(
            &db.handle,
            &lib.id,
            path,
            test_support::SeedMediaItemOptions {
                season_id: Some(season.id.clone()),
                ..Default::default()
            },
        )
        .await;
    }

    let counts = count_by_show_ids(&db.pool, &[show_one.id.clone(), show_two.id.clone()])
        .await
        .expect("batch count");
    assert_eq!(counts.get(&show_one.id), Some(&2));
    assert_eq!(counts.get(&show_two.id), Some(&1));
    assert!(
        count_by_show_ids(&db.pool, &[])
            .await
            .expect("empty batch skips query")
            .is_empty()
    );
}
