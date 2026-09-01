//! Media marker repository tests — precedence ordering and the
//! source-scoped layering of D-2.

use super::model::{MarkerKind, MarkerSource, MediaMarker, NewMarker};
use crate::domain::ItemId;
use crate::models::media_item::{self, NewMediaItem};
use crate::models::media_marker::{clear_manual, find_by_item, replace_kind};
use crate::test_support::{now_secs, seed_library, test_db};
use crate::write_actor::WriteActorHandle;

async fn seed_item(handle: &WriteActorHandle) -> ItemId {
    let t = now_secs();
    let lib = seed_library(
        handle,
        "Movies",
        crate::models::library::LibraryType::Movie,
        "",
    )
    .await;
    media_item::insert(
        handle,
        &NewMediaItem::builder()
            .library_id(lib.id)
            .path("/movies/marked.mkv".to_owned())
            .size(1_000)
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
    .expect("seed item")
    .id
}

fn marker(kind: MarkerKind, source: MarkerSource, start: f64, end: Option<f64>) -> NewMarker {
    NewMarker {
        kind,
        start_seconds: start,
        end_seconds: end,
        source,
        confidence: None,
        derived_from_chapter_id: None,
        detection_method: None,
    }
}

#[tokio::test]
async fn find_by_item_orders_manual_before_detection_before_embedded() {
    let db = test_db().await;
    let item = seed_item(&db.handle).await;

    // Write the three layers for the same intro window — including identical
    // start_seconds, which the (item, kind, source, start) unique index must
    // allow (D-2 layering, R2.1).
    let embedded = marker(MarkerKind::Intro, MarkerSource::Embedded, 60.0, Some(90.0));
    replace_kind(
        &db.handle,
        item.clone(),
        MarkerKind::Intro,
        MarkerSource::Embedded,
        &[embedded],
    )
    .await
    .expect("write embedded");
    let detection = marker(MarkerKind::Intro, MarkerSource::Detection, 60.0, Some(90.0));
    replace_kind(
        &db.handle,
        item.clone(),
        MarkerKind::Intro,
        MarkerSource::Detection,
        &[detection],
    )
    .await
    .expect("write detection");
    let manual = marker(MarkerKind::Intro, MarkerSource::Manual, 65.0, Some(95.0));
    replace_kind(
        &db.handle,
        item.clone(),
        MarkerKind::Intro,
        MarkerSource::Manual,
        &[manual],
    )
    .await
    .expect("write manual");

    let markers = find_by_item(&db.pool, item.clone()).await.expect("find");
    assert_eq!(markers.len(), 3);
    assert_eq!(markers[0].source, MarkerSource::Manual);
    assert_eq!(markers[1].source, MarkerSource::Detection);
    assert_eq!(markers[2].source, MarkerSource::Embedded);
}

#[tokio::test]
async fn replace_kind_is_source_scoped_and_clears_that_layer() {
    let db = test_db().await;
    let item = seed_item(&db.handle).await;

    let embedded = marker(MarkerKind::Intro, MarkerSource::Embedded, 60.0, Some(90.0));
    replace_kind(
        &db.handle,
        item.clone(),
        MarkerKind::Intro,
        MarkerSource::Embedded,
        &[embedded],
    )
    .await
    .expect("write embedded");
    let detection = marker(
        MarkerKind::Intro,
        MarkerSource::Detection,
        70.0,
        Some(100.0),
    );
    replace_kind(
        &db.handle,
        item.clone(),
        MarkerKind::Intro,
        MarkerSource::Detection,
        &[detection],
    )
    .await
    .expect("write detection");

    // Replacing the detection layer with an empty slice clears only it.
    replace_kind(
        &db.handle,
        item.clone(),
        MarkerKind::Intro,
        MarkerSource::Detection,
        &[],
    )
    .await
    .expect("clear detection");
    let markers = find_by_item(&db.pool, item.clone()).await.expect("find");
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].source, MarkerSource::Embedded);
}

#[tokio::test]
async fn clear_manual_restores_automatic_markers() {
    let db = test_db().await;
    let item = seed_item(&db.handle).await;

    let embedded = marker(MarkerKind::Intro, MarkerSource::Embedded, 60.0, Some(90.0));
    replace_kind(
        &db.handle,
        item.clone(),
        MarkerKind::Intro,
        MarkerSource::Embedded,
        &[embedded],
    )
    .await
    .expect("write embedded");
    let manual = marker(MarkerKind::Intro, MarkerSource::Manual, 65.0, Some(95.0));
    replace_kind(
        &db.handle,
        item.clone(),
        MarkerKind::Intro,
        MarkerSource::Manual,
        &[manual],
    )
    .await
    .expect("write manual");

    clear_manual(&db.handle, item.clone(), MarkerKind::Intro)
        .await
        .expect("clear manual");

    let markers = find_by_item(&db.pool, item.clone()).await.expect("find");
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].source, MarkerSource::Embedded);
}

#[tokio::test]
async fn chapters_are_point_or_interval_markers_in_start_order() {
    let db = test_db().await;
    let item = seed_item(&db.handle).await;

    let chapters = vec![
        marker(MarkerKind::Chapter, MarkerSource::Embedded, 0.0, Some(90.0)),
        // A point-like chapter with no end (allowed for chapters, D-4).
        marker(MarkerKind::Chapter, MarkerSource::Embedded, 90.0, None),
    ];
    replace_kind(
        &db.handle,
        item.clone(),
        MarkerKind::Chapter,
        MarkerSource::Embedded,
        &chapters,
    )
    .await
    .expect("write chapters");

    let markers: Vec<MediaMarker> = find_by_item(&db.pool, item).await.expect("find");
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0].start_seconds, 0.0);
    assert!(markers[0].end_seconds.is_some());
    assert_eq!(markers[1].start_seconds, 90.0);
    assert!(markers[1].end_seconds.is_none());
}
