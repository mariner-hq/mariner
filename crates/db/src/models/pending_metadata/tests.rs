use super::*;
use crate::models::{LibraryType, NewMediaMetadata};
use crate::test_support;
use crate::test_support::{insert_media_metadata, seed_library, seed_media_item, seed_tv_show};

fn metadata(
    item_id: crate::ItemId,
    title: &str,
    provider: &str,
    needs_review: bool,
) -> NewMediaMetadata {
    let now = test_support::now_secs();
    NewMediaMetadata::builder()
        .media_item_id(item_id)
        .title(title.to_owned())
        .provider(Some(provider.to_owned()))
        .needs_review(needs_review)
        .created_at(now)
        .updated_at(now)
        .build()
        .expect("valid metadata")
}

#[tokio::test]
async fn lists_movie_items_and_tv_shows_together() {
    let db = test_support::test_db().await;
    let movies = seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
    let tv = seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
    let movie = seed_media_item(&db.handle, &movies.id, "/movies/Pending.mkv").await;
    let show = seed_tv_show(&db.handle, &tv.id, "Pending Show", None).await;

    let rows = list(&db.pool, &PendingMetadataFilter::default(), 0, 0)
        .await
        .expect("pending list");

    assert_eq!(rows.len(), 2);
    let movie_row = rows
        .iter()
        .find(|r| r.id == movie.id.as_str())
        .expect("movie row");
    assert_eq!(movie_row.kind, "item");
    assert_eq!(movie_row.media_type, "movie");
    assert_eq!(movie_row.library_name, "Movies");
    assert_eq!(movie_row.path.as_deref(), Some("/movies/Pending.mkv"));
    assert_eq!(movie_row.bucket, "missing");
    assert_eq!(movie_row.reason(), None);

    let show_row = rows
        .iter()
        .find(|r| r.id == show.id.as_str())
        .expect("show row");
    assert_eq!(show_row.kind, "show");
    assert_eq!(show_row.media_type, "tv");
    assert_eq!(show_row.path, None);
    assert_eq!(show_row.bucket, "missing");
    assert_eq!(show_row.reason().as_deref(), Some("missing poster"));
}

#[tokio::test]
async fn matched_movie_missing_poster_is_pending_with_a_reason() {
    let db = test_support::test_db().await;
    let movies = seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
    let item = seed_media_item(&db.handle, &movies.id, "/movies/The Deal.mp4").await;
    insert_media_metadata(
        &db.handle,
        &metadata(item.id.clone(), "The Deal", "tmdb", false),
    )
    .await
    .expect("movie metadata");

    let rows = list(&db.pool, &PendingMetadataFilter::default(), 0, 0)
        .await
        .expect("pending list");
    let row = rows
        .iter()
        .find(|r| r.id == item.id.as_str())
        .expect("matched movie missing poster is pending");
    assert_eq!(row.bucket, "missing");
    assert!(row.missing_poster);
    assert_eq!(row.reason().as_deref(), Some("missing poster"));
}

#[tokio::test]
async fn unmatched_bucket_scopes_to_movie_items_and_tv_shows() {
    let db = test_support::test_db().await;
    let movies = seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
    let music = seed_library(&db.handle, "Music", LibraryType::Music, "/music").await;
    let tv = seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
    let movie = seed_media_item(&db.handle, &movies.id, "/movies/Unmatched.mkv").await;
    insert_media_metadata(
        &db.handle,
        &metadata(movie.id.clone(), "Unmatched Movie", "fallback", false),
    )
    .await
    .expect("movie metadata");
    let track = seed_media_item(&db.handle, &music.id, "/music/Track.flac").await;
    insert_media_metadata(
        &db.handle,
        &metadata(track.id.clone(), "Track", "fallback", false),
    )
    .await
    .expect("track metadata");
    let show = seed_tv_show(&db.handle, &tv.id, "Unmatched Show", None).await;

    let filter = PendingMetadataFilter {
        bucket: Some(PendingBucket::Unmatched),
        ..Default::default()
    };
    let rows = list(&db.pool, &filter, 0, 0).await.expect("unmatched rows");
    let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    assert!(
        ids.contains(&movie.id.as_str()),
        "fallback movie is unmatched"
    );
    assert!(ids.contains(&show.id.as_str()), "keyless show is unmatched");
    assert!(
        !ids.contains(&track.id.as_str()),
        "music tracks stay out of the movie/TV queue"
    );
    assert_eq!(count(&db.pool, &filter).await.unwrap(), 2);
    let show_row = rows.iter().find(|row| row.id == show.id.as_str()).unwrap();
    assert_eq!(show_row.bucket, "unmatched");
    assert_eq!(
        show_row.reason(),
        None,
        "matches the health unmatched-show row"
    );

    let (show_total, show_rows) = crate::models::tv_show::unmatched_shows(&db.pool)
        .await
        .expect("unmatched shows");
    assert_eq!(show_total, 1);
    assert_eq!(show_rows[0].id, show.id);
    assert_eq!(show_rows[0].title, "Unmatched Show");
    assert_eq!(show_rows[0].reason, "");
}

#[tokio::test]
async fn carries_item_bucket_and_filters_by_kind_library_and_bucket() {
    let db = test_support::test_db().await;
    let movies = seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
    let tv = seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
    let missing = seed_media_item(&db.handle, &movies.id, "/movies/Missing.mkv").await;
    let review = seed_media_item(&db.handle, &movies.id, "/movies/Review.mkv").await;
    let fallback = seed_media_item(&db.handle, &movies.id, "/movies/Fallback.mkv").await;
    insert_media_metadata(
        &db.handle,
        &metadata(review.id.clone(), "Review", "tmdb", true),
    )
    .await
    .expect("review metadata");
    insert_media_metadata(
        &db.handle,
        &metadata(fallback.id.clone(), "Fallback", "fallback", false),
    )
    .await
    .expect("fallback metadata");
    seed_tv_show(&db.handle, &tv.id, "Show", None).await;

    let all = list(&db.pool, &PendingMetadataFilter::default(), 0, 0)
        .await
        .expect("all pending");
    assert_eq!(all.len(), 4);
    assert_eq!(
        all.iter()
            .find(|r| r.id == review.id.as_str())
            .map(|r| r.bucket.as_str()),
        Some("needs_review")
    );
    assert_eq!(
        all.iter()
            .find(|r| r.id == fallback.id.as_str())
            .map(|r| r.bucket.as_str()),
        Some("fallback")
    );
    assert_eq!(
        all.iter()
            .find(|r| r.id == missing.id.as_str())
            .map(|r| r.bucket.as_str()),
        Some("missing")
    );

    let movie_only = PendingMetadataFilter {
        kind: Some(PendingKind::Movie),
        ..Default::default()
    };
    assert_eq!(list(&db.pool, &movie_only, 0, 0).await.unwrap().len(), 3);

    let tv_only = PendingMetadataFilter {
        kind: Some(PendingKind::Tv),
        ..Default::default()
    };
    assert_eq!(list(&db.pool, &tv_only, 0, 0).await.unwrap().len(), 1);

    let by_library = PendingMetadataFilter {
        library_id: Some(tv.id.clone()),
        ..Default::default()
    };
    assert_eq!(list(&db.pool, &by_library, 0, 0).await.unwrap().len(), 1);

    let fallback_only = PendingMetadataFilter {
        bucket: Some(PendingBucket::Fallback),
        ..Default::default()
    };
    let rows = list(&db.pool, &fallback_only, 0, 0).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, fallback.id.as_str());
    assert_eq!(count(&db.pool, &fallback_only).await.unwrap(), 1);
}

#[tokio::test]
async fn paginates_and_limit_zero_returns_everything() {
    let db = test_support::test_db().await;
    let movies = seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
    for name in ["A", "B", "C"] {
        seed_media_item(&db.handle, &movies.id, &format!("/movies/{name}.mkv")).await;
    }

    let filtered = PendingMetadataFilter::default();
    let page = list(&db.pool, &filtered, 2, 0).await.expect("page 1");
    assert_eq!(page.len(), 2);
    assert_eq!(count(&db.pool, &filtered).await.expect("count"), 3);

    let page2 = list(&db.pool, &filtered, 2, 2).await.expect("page 2");
    assert_eq!(page2.len(), 1);
    assert_ne!(page[0].id, page2[0].id);

    let all = list(&db.pool, &filtered, 0, 0).await.expect("all");
    assert_eq!(all.len(), 3);
}

#[tokio::test]
async fn excludes_vanished_files() {
    let db = test_support::test_db().await;
    let movies = seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
    let present = seed_media_item(&db.handle, &movies.id, "/movies/Present.mkv").await;
    let vanished = seed_media_item(&db.handle, &movies.id, "/movies/Vanished.mkv").await;
    crate::models::media_item::mark_missing(
        &db.pool,
        &db.handle,
        vanished.id.clone(),
        test_support::now_secs(),
    )
    .await
    .expect("mark missing");

    let rows = list(&db.pool, &PendingMetadataFilter::default(), 0, 0)
        .await
        .expect("pending list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, present.id.as_str());
}
