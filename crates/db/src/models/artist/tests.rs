use crate::models::error::ModelError;
use uuid::Uuid;

use super::*;
use crate::models::LibraryType;
use crate::test_support;
use crate::{AlbumId, ArtistId, LibraryId};
use mariner_types::ContentRestriction;

fn now() -> i64 {
    test_support::now_secs()
}

/// Seed an artist with one album whose single track lives in `library_id`;
/// optionally rate the track so the parental ceiling can be exercised.
async fn seed_artist_with_track(
    db: &test_support::TestDb,
    name: &str,
    library_id: &LibraryId,
    path: &str,
    content_rating: Option<&str>,
) -> (ArtistId, AlbumId) {
    let handle = &db.handle;
    let t = now();
    let artist = test_support::seed_artist(handle, name).await;

    let album = test_support::insert_album(
        handle,
        &crate::models::NewAlbum::builder()
            .artist_id(artist.id.clone())
            .title("An Album")
            .year(Some(2000))
            .provider_id(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewAlbum"),
    )
    .await
    .expect("insert album");

    let track = test_support::seed_media_item_with(
        handle,
        library_id,
        path,
        test_support::SeedMediaItemOptions {
            album_id: Some(album.id.clone()),
            track_number: Some(1),
            ..Default::default()
        },
    )
    .await;

    if let Some(rating) = content_rating {
        test_support::insert_media_metadata(
            handle,
            &crate::models::NewMediaMetadata::builder()
                .media_item_id(track.id)
                .title("Track")
                .content_rating(Some(rating.to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert track metadata");
    }

    (artist.id, album.id)
}

#[tokio::test]
async fn insert_and_query_artist() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();

    let artist = test_support::insert_artist(
        &db.handle,
        &NewArtist::builder()
            .name("Radiohead")
            .provider_id(Some("mb-123".to_owned()))
            .provider(Some("musicbrainz".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewArtist"),
    )
    .await
    .expect("insert artist");

    assert_eq!(artist.name, "Radiohead");
    assert_eq!(artist.provider_id.as_deref(), Some("mb-123"));
    assert!(Uuid::parse_str(artist.id.as_str()).is_ok());

    let found = find_by_id(&pool, artist.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, artist.id);
    assert_eq!(found.name, "Radiohead");
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let pool = test_support::test_pool().await;

    let missing = ArtistId::new();
    let err = find_by_id(&pool, missing.clone())
        .await
        .expect_err("should fail");
    assert!(
        matches!(&err, ModelError::ArtistNotFound(id) if id == &missing.to_string()),
        "expected ArtistNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_by_name_returns_artist_when_found() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();

    test_support::seed_artist(&db.handle, "Miles Davis").await;

    let found = find_by_name(&pool, "Miles Davis")
        .await
        .expect("find_by_name");
    assert!(found.is_some());
    assert_eq!(found.unwrap().name, "Miles Davis");
}

#[tokio::test]
async fn find_by_name_returns_none_when_not_found() {
    let pool = test_support::test_pool().await;

    let found = find_by_name(&pool, "Nobody").await.expect("find_by_name");
    assert!(found.is_none());
}

#[tokio::test]
async fn delete_artist_succeeds_when_no_albums() {
    let db = test_support::test_db().await;

    let artist = test_support::seed_artist(&db.handle, "Nirvana").await;

    delete(&db.handle, artist.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&db.pool, artist.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::ArtistNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_artist_is_noop() {
    let db = test_support::test_db().await;
    delete(&db.handle, ArtistId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_artist_with_albums_fails() {
    let db = test_support::test_db().await;
    let t = now();

    let artist = test_support::seed_artist(&db.handle, "Portishead").await;

    // Insert an album under the artist (no factory that accepts an explicit
    // artist_id — seed_album creates its own artist internally).
    let _album = test_support::insert_album(
        &db.handle,
        &crate::models::NewAlbum::builder()
            .artist_id(artist.id.clone())
            .title("Dummy")
            .year(Some(1994))
            .provider_id(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewAlbum"),
    )
    .await
    .expect("insert album");

    // The delete should fail on the foreign-key constraint.
    let err = delete(&db.handle, artist.id.clone())
        .await
        .expect_err("delete should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );

    let found = find_by_id(&db.pool, artist.id)
        .await
        .expect("artist still exists");
    assert_eq!(found.name, "Portishead");
}

#[tokio::test]
async fn find_all_visible_omits_artists_with_only_ungranted_tracks() {
    let db = test_support::test_db().await;
    let granted =
        test_support::seed_library(&db.handle, "Granted Music", LibraryType::Music, "").await;
    let hidden =
        test_support::seed_library(&db.handle, "Hidden Music", LibraryType::Music, "").await;

    let (visible, _) = seed_artist_with_track(
        &db,
        "Visible Artist",
        &granted.id,
        "/music/visible/01.flac",
        None,
    )
    .await;
    let (hidden_artist, _) = seed_artist_with_track(
        &db,
        "Hidden Artist",
        &hidden.id,
        "/music/hidden/01.flac",
        None,
    )
    .await;

    let allowed = [granted.id.clone()];
    let all = find_all_visible(
        &db.pool,
        None,
        Some(&allowed),
        mariner_types::PageWindow::default(),
    )
    .await
    .expect("find_all_visible");
    assert_eq!(all.len(), 1, "only the granted library's artist is listed");
    assert_eq!(all[0].id, visible);

    let err = find_by_id_visible(&db.pool, hidden_artist.clone(), None, Some(&allowed))
        .await
        .expect_err("an ungranted artist does not exist to this viewer");
    assert!(
        matches!(&err, ModelError::ArtistNotFound(id) if id == &hidden_artist.to_string()),
        "expected ArtistNotFound, got: {err}"
    );

    let found = find_by_id_visible(&db.pool, visible, None, Some(&allowed))
        .await
        .expect("the granted artist resolves by id");
    assert_eq!(found.name, "Visible Artist");
}

#[tokio::test]
async fn find_all_visible_includes_artist_after_the_library_is_granted() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;
    let (artist, _) =
        seed_artist_with_track(&db, "Boards of Canada", &lib.id, "/music/boc/01.flac", None).await;

    // Granted nothing: the artist does not exist to this viewer.
    let no_grants: [LibraryId; 0] = [];
    assert!(
        find_all_visible(
            &db.pool,
            None,
            Some(&no_grants),
            mariner_types::PageWindow::default()
        )
        .await
        .expect("no grants")
        .is_empty()
    );
    let err = find_by_id_visible(&db.pool, artist.clone(), None, Some(&no_grants))
        .await
        .expect_err("no grants hides the artist by id too");
    assert!(matches!(err, ModelError::ArtistNotFound(_)));

    // Granted the library: the artist appears and resolves by id.
    let allowed = [lib.id.clone()];
    let visible = find_all_visible(
        &db.pool,
        None,
        Some(&allowed),
        mariner_types::PageWindow::default(),
    )
    .await
    .expect("granted");
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, artist);
    assert!(
        find_by_id_visible(&db.pool, artist, None, Some(&allowed))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn find_all_visible_respects_the_content_ceiling() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;
    let (artist, _) = seed_artist_with_track(
        &db,
        "Loud Artist",
        &lib.id,
        "/music/loud/01.flac",
        Some("R"),
    )
    .await;
    let allowed = [lib.id.clone()];

    // Unrestricted: the artist is visible.
    assert_eq!(
        find_all_visible(
            &db.pool,
            None,
            Some(&allowed),
            mariner_types::PageWindow::default()
        )
        .await
        .expect("unrestricted")
        .len(),
        1
    );

    // A PG-13 ceiling hides the R-rated-only artist, list and detail alike.
    let pg13 = ContentRestriction::from_max_rating("PG-13");
    assert!(
        find_all_visible(
            &db.pool,
            Some(&pg13),
            Some(&allowed),
            mariner_types::PageWindow::default()
        )
        .await
        .expect("restricted")
        .is_empty(),
        "an artist whose only track exceeds the ceiling must not be listed"
    );
    let err = find_by_id_visible(&db.pool, artist, Some(&pg13), Some(&allowed))
        .await
        .expect_err("an over-restricted artist does not exist to this viewer");
    assert!(matches!(err, ModelError::ArtistNotFound(_)));
}

#[tokio::test]
async fn find_by_name_normalizes_unicode_casing() {
    let db = test_support::test_db().await;
    let t = now();
    let normalized = mariner_types::normalize_name("Élite");
    let artist = test_support::insert_artist(
        &db.handle,
        &NewArtist::builder()
            .name(normalized.clone())
            .provider_id(None)
            .provider(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewArtist"),
    )
    .await
    .expect("insert artist");

    for query in ["élite", "ÉLITE", " Élite "] {
        let found = find_by_normalized_name(&db.pool, query)
            .await
            .expect("find")
            .expect("artist exists");
        assert_eq!(found.id, artist.id, "{query:?} must match normalized name");
    }
}
