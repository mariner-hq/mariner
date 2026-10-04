//! Repository tests for the `subtitles` table.

use super::model::{NewSubtitle, SubtitleSource};
use super::repo::*;
use crate::models::library::LibraryType;
use crate::models::media_item::{self, NewMediaItem};
use crate::test_support;
use crate::ItemId;

fn now() -> i64 {
    test_support::now_secs()
}

async fn seed_item(handle: &crate::write_actor::WriteActorHandle, suffix: &str) -> ItemId {
    let lib = test_support::seed_library(
        handle,
        &format!("SubtitleLib_{suffix}"),
        LibraryType::Movie,
        "",
    )
    .await;
    let t = lib.created_at;

    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path(format!("/movies/{suffix}.mkv"))
            .size(1_000_000)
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
    .expect("insert item")
    .id
}

fn new_embedded(item_id: &ItemId, track_index: i64, language: &str) -> NewSubtitle {
    NewSubtitle {
        media_item_id: item_id.clone(),
        language: Some(language.to_owned()),
        title: None,
        format: "srt".to_owned(),
        source: SubtitleSource::Embedded,
        forced: false,
        is_default: true,
        hearing_impaired: false,
        track_index: Some(track_index),
        file_path: None,
        converted_path: None,
        provider: None,
        provider_file_id: None,
        created_at: now(),
        updated_at: now(),
    }
}

fn new_external(item_id: &ItemId, path: &str, language: Option<&str>) -> NewSubtitle {
    NewSubtitle {
        media_item_id: item_id.clone(),
        language: language.map(str::to_owned),
        title: None,
        format: "vtt".to_owned(),
        source: SubtitleSource::External,
        forced: false,
        is_default: false,
        hearing_impaired: false,
        track_index: None,
        file_path: Some(path.to_owned()),
        converted_path: None,
        provider: None,
        provider_file_id: None,
        created_at: now(),
        updated_at: now(),
    }
}

#[tokio::test]
async fn insert_and_find_round_trip_with_ordering() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let item_id = seed_item(&db.handle, "roundtrip").await;

    insert_or_ignore(
        &db.handle,
        &new_external(&item_id, "/movies/z.srt", Some("fra")),
    )
    .await
    .expect("insert external");
    insert_or_ignore(&db.handle, &new_embedded(&item_id, 2, "eng"))
        .await
        .expect("insert embedded 2");
    insert_or_ignore(&db.handle, &new_embedded(&item_id, 1, "fra"))
        .await
        .expect("insert embedded 1");

    let rows = find_by_media_item_id(&pool, item_id)
        .await
        .expect("find rows");
    assert_eq!(rows.len(), 3);
    // Embedded rows first (ordered by track_index), then external by path.
    assert_eq!(rows[0].source, SubtitleSource::Embedded);
    assert_eq!(rows[0].track_index, Some(1));
    assert_eq!(rows[0].language.as_deref(), Some("fra"));
    assert!(rows[0].is_default);
    assert_eq!(rows[1].source, SubtitleSource::Embedded);
    assert_eq!(rows[1].track_index, Some(2));
    assert_eq!(rows[1].language.as_deref(), Some("eng"));
    assert_eq!(rows[2].source, SubtitleSource::External);
    assert_eq!(rows[2].track_index, None);
    assert_eq!(rows[2].file_path.as_deref(), Some("/movies/z.srt"));
    assert_eq!(rows[2].language.as_deref(), Some("fra"));
}

#[tokio::test]
async fn insert_or_ignore_deduplicates_embedded_tracks() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let item_id = seed_item(&db.handle, "dedupe").await;

    insert_or_ignore(&db.handle, &new_embedded(&item_id, 1, "eng"))
        .await
        .expect("first insert");
    insert_or_ignore(&db.handle, &new_embedded(&item_id, 1, "eng"))
        .await
        .expect("second insert");

    let rows = find_by_media_item_id(&pool, item_id)
        .await
        .expect("find rows");
    assert_eq!(
        rows.len(),
        1,
        "re-discovery must not duplicate embedded tracks"
    );
}

#[tokio::test]
async fn insert_or_ignore_does_not_dedupe_distinct_external_paths() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let item_id = seed_item(&db.handle, "externals").await;

    insert_or_ignore(&db.handle, &new_external(&item_id, "/movies/a.srt", None))
        .await
        .expect("a");
    insert_or_ignore(&db.handle, &new_external(&item_id, "/movies/b.srt", None))
        .await
        .expect("b");

    let rows = find_by_media_item_id(&pool, item_id)
        .await
        .expect("find rows");
    assert_eq!(rows.len(), 2, "two distinct sidecars must both be kept");
}

#[tokio::test]
async fn find_by_id_and_item_scopes_to_owning_item() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let item_a = seed_item(&db.handle, "owner_a").await;
    let item_b = seed_item(&db.handle, "owner_b").await;

    insert_or_ignore(&db.handle, &new_embedded(&item_a, 1, "eng"))
        .await
        .expect("insert");

    let rows = find_by_media_item_id(&pool, item_a.clone())
        .await
        .expect("rows for a");
    let track_id = rows[0].id.clone();

    let found = find_by_id_and_item(&pool, track_id.clone(), item_a)
        .await
        .expect("query a");
    assert!(found.is_some(), "owner item must see its own track");

    let not_found = find_by_id_and_item(&pool, track_id, item_b)
        .await
        .expect("query b");
    assert!(not_found.is_none(), "another item must not see the track");
}

#[tokio::test]
async fn mark_extracted_and_mark_converted_update_paths() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let item_id = seed_item(&db.handle, "paths").await;

    insert_or_ignore(&db.handle, &new_embedded(&item_id, 1, "eng"))
        .await
        .expect("insert");
    let rows = find_by_media_item_id(&pool, item_id.clone())
        .await
        .expect("rows");
    let track_id = rows[0].id.clone();
    assert!(rows[0].file_path.is_none());
    assert!(rows[0].converted_path.is_none());

    mark_extracted(&db.handle, track_id.clone(), "/cache/1.srt")
        .await
        .expect("mark extracted");
    mark_converted(&db.handle, track_id, "/cache/1.vtt")
        .await
        .expect("mark converted");

    let rows = find_by_media_item_id(&pool, item_id).await.expect("rows");
    assert_eq!(rows[0].file_path.as_deref(), Some("/cache/1.srt"));
    assert_eq!(rows[0].converted_path.as_deref(), Some("/cache/1.vtt"));
}

#[tokio::test]
async fn find_by_media_item_id_returns_empty_for_unscanned_item() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let item_id = seed_item(&db.handle, "empty").await;

    let rows = find_by_media_item_id(&pool, item_id)
        .await
        .expect("find rows");
    assert!(rows.is_empty());
}
