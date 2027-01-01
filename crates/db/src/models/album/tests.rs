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

async fn seed_artist(handle: &crate::write_actor::WriteActorHandle) -> ArtistId {
    test_support::seed_artist(handle, "Radiohead").await.id
}

/// Seed an album for `artist_id` with a single track in `library_id`, so its
/// viewer visibility can be derived from that track.
async fn seed_album_with_track(
    db: &test_support::TestDb,
    artist_id: &ArtistId,
    title: &str,
    year: i64,
    library_id: &LibraryId,
    path: &str,
) -> AlbumId {
    seed_album_with_track_rated(db, artist_id, title, year, library_id, path, None).await
}

/// [`seed_album_with_track`] with an optional content rating on the track.
async fn seed_album_with_track_rated(
    db: &test_support::TestDb,
    artist_id: &ArtistId,
    title: &str,
    year: i64,
    library_id: &LibraryId,
    path: &str,
    content_rating: Option<&str>,
) -> AlbumId {
    let handle = &db.handle;
    let t = now();
    let album = test_support::insert_album(
        handle,
        &NewAlbum::builder()
            .artist_id(artist_id.clone())
            .title(title)
            .year(Some(year))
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
                .title(title)
                .content_rating(Some(rating.to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert track metadata");
    }

    album.id
}

#[tokio::test]
async fn insert_and_query_album() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let artist_id = seed_artist(&db.handle).await;

    let album = test_support::insert_album(
        &db.handle,
        &NewAlbum::builder()
            .artist_id(artist_id.clone())
            .title("OK Computer")
            .year(Some(1997))
            .provider_id(Some("mb-456".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewAlbum"),
    )
    .await
    .expect("insert album");

    assert_eq!(album.artist_id, artist_id);
    assert_eq!(album.title, "OK Computer");
    assert_eq!(album.year, Some(1997));
    assert!(Uuid::parse_str(album.id.as_str()).is_ok());

    let found = find_by_id(&pool, album.id.clone())
        .await
        .expect("find_by_id");
    assert_eq!(found.id, album.id);
    assert_eq!(found.title, "OK Computer");
}

#[tokio::test]
async fn find_by_id_returns_not_found_for_nonexistent_id() {
    let pool = test_support::test_pool().await;

    let missing = AlbumId::new();
    let err = find_by_id(&pool, missing.clone())
        .await
        .expect_err("should fail");
    assert!(
        matches!(&err, ModelError::AlbumNotFound(id) if id == &missing.to_string()),
        "expected AlbumNotFound, got: {err}"
    );
}

#[tokio::test]
async fn find_by_artist_id_returns_albums_ordered() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let artist_id = seed_artist(&db.handle).await;

    test_support::insert_album(
        &db.handle,
        &NewAlbum::builder()
            .artist_id(artist_id.clone())
            .title("In Rainbows")
            .year(Some(2007))
            .provider_id(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewAlbum"),
    )
    .await
    .expect("album 2007");

    test_support::insert_album(
        &db.handle,
        &NewAlbum::builder()
            .artist_id(artist_id.clone())
            .title("Kid A")
            .year(Some(2000))
            .provider_id(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewAlbum"),
    )
    .await
    .expect("album 2000");

    let albums = find_by_artist_id(&pool, artist_id)
        .await
        .expect("find_by_artist_id");
    assert_eq!(albums.len(), 2);
    assert_eq!(albums[0].title, "Kid A"); // ordered by year (2000)
    assert_eq!(albums[1].title, "In Rainbows"); // then 2007
}

#[tokio::test]
async fn find_by_artist_id_returns_empty_when_none() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let artist_id = seed_artist(&db.handle).await;

    let albums = find_by_artist_id(&pool, artist_id)
        .await
        .expect("find_by_artist_id");
    assert!(albums.is_empty());
}

#[tokio::test]
async fn delete_album_succeeds_when_no_media_items() {
    let db = test_support::test_db().await;
    let t = now();
    let artist_id = seed_artist(&db.handle).await;

    let album = test_support::insert_album(
        &db.handle,
        &NewAlbum::builder()
            .artist_id(artist_id)
            .title("The Bends")
            .year(Some(1995))
            .provider_id(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewAlbum"),
    )
    .await
    .expect("insert album");

    delete(&db.handle, album.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&db.pool, album.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::AlbumNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_album_is_noop() {
    let db = test_support::test_db().await;
    delete(&db.handle, AlbumId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_album_with_linked_media_items_fails() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let t = now();
    let artist_id = seed_artist(&db.handle).await;

    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;

    let album = test_support::insert_album(
        &db.handle,
        &NewAlbum::builder()
            .artist_id(artist_id)
            .title("Kid A")
            .year(Some(2000))
            .provider_id(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewAlbum"),
    )
    .await
    .expect("insert album");

    let _item = crate::models::media_item::insert(
        &db.handle,
        &crate::models::NewMediaItem::builder()
            .library_id(lib.id)
            .path("/music/kid_a/01_everything_in_its_right_place.flac".to_owned())
            .size(50_000_000)
            .mtime(t)
            .created_at(t)
            .updated_at(t)
            .season_id(None)
            .episode_number(None)
            .album_id(Some(album.id.clone()))
            .track_number(Some(1))
            .build()
            .expect("valid NewMediaItem"),
    )
    .await
    .expect("insert media item");

    // The delete should fail on the foreign-key constraint.
    let err = delete(&db.handle, album.id.clone())
        .await
        .expect_err("delete should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );

    let found = find_by_id(&pool, album.id)
        .await
        .expect("album still exists");
    assert_eq!(found.title, "Kid A");
}

#[tokio::test]
async fn visible_album_reads_omit_albums_with_only_ungranted_tracks() {
    let db = test_support::test_db().await;
    let granted =
        test_support::seed_library(&db.handle, "Granted Music", LibraryType::Music, "").await;
    let hidden =
        test_support::seed_library(&db.handle, "Hidden Music", LibraryType::Music, "").await;
    let artist_id = seed_artist(&db.handle).await;

    let visible = seed_album_with_track(
        &db,
        &artist_id,
        "Visible Album",
        2000,
        &granted.id,
        "/music/visible/01.flac",
    )
    .await;
    let hidden_album = seed_album_with_track(
        &db,
        &artist_id,
        "Hidden Album",
        2001,
        &hidden.id,
        "/music/hidden/01.flac",
    )
    .await;

    let allowed = [granted.id.clone()];
    let albums = find_by_artist_id_visible(
        &db.pool,
        artist_id,
        None,
        Some(&allowed),
        mariner_types::PageWindow::default(),
    )
    .await
    .expect("visible albums");
    assert_eq!(
        albums.len(),
        1,
        "only the granted library's album is listed"
    );
    assert_eq!(albums[0].id, visible);

    let err = find_by_id_visible(&db.pool, hidden_album.clone(), None, Some(&allowed))
        .await
        .expect_err("an ungranted album does not exist to this viewer");
    assert!(
        matches!(&err, ModelError::AlbumNotFound(id) if id == &hidden_album.to_string()),
        "expected AlbumNotFound, got: {err}"
    );

    let found = find_by_id_visible(&db.pool, visible, None, Some(&allowed))
        .await
        .expect("the granted album resolves by id");
    assert_eq!(found.title, "Visible Album");
}

#[tokio::test]
async fn visible_album_reads_include_album_after_the_library_is_granted() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;
    let artist_id = seed_artist(&db.handle).await;
    let album = seed_album_with_track(
        &db,
        &artist_id,
        "OK Computer",
        1997,
        &lib.id,
        "/music/ok_computer/01.flac",
    )
    .await;

    // Granted nothing: the album does not exist to this viewer.
    let no_grants: [LibraryId; 0] = [];
    assert!(
        find_by_artist_id_visible(
            &db.pool,
            artist_id.clone(),
            None,
            Some(&no_grants),
            mariner_types::PageWindow::default()
        )
        .await
        .expect("no grants")
        .is_empty()
    );
    let err = find_by_id_visible(&db.pool, album.clone(), None, Some(&no_grants))
        .await
        .expect_err("no grants hides the album by id too");
    assert!(matches!(err, ModelError::AlbumNotFound(_)));

    // Granted the library: the album appears and resolves by id.
    let allowed = [lib.id.clone()];
    let albums = find_by_artist_id_visible(
        &db.pool,
        artist_id,
        None,
        Some(&allowed),
        mariner_types::PageWindow::default(),
    )
    .await
    .expect("granted");
    assert_eq!(albums.len(), 1);
    assert_eq!(albums[0].id, album);
    assert!(
        find_by_id_visible(&db.pool, album, None, Some(&allowed))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn counts_by_artist_ids_visible_counts_only_albums_with_visible_tracks() {
    let db = test_support::test_db().await;
    let granted =
        test_support::seed_library(&db.handle, "Granted Music", LibraryType::Music, "").await;
    let hidden =
        test_support::seed_library(&db.handle, "Hidden Music", LibraryType::Music, "").await;
    let artist_id = seed_artist(&db.handle).await;

    // Two albums: one with a granted track, one whose only track is hidden.
    seed_album_with_track(
        &db,
        &artist_id,
        "Granted Album",
        2000,
        &granted.id,
        "/music/granted/01.flac",
    )
    .await;
    seed_album_with_track(
        &db,
        &artist_id,
        "Hidden Album",
        2001,
        &hidden.id,
        "/music/hidden/01.flac",
    )
    .await;

    let allowed = [granted.id.clone()];
    let counts = counts_by_artist_ids_visible(
        &db.pool,
        std::slice::from_ref(&artist_id),
        None,
        Some(&allowed),
    )
    .await
    .expect("counts");
    assert_eq!(
        counts.get(&artist_id).copied(),
        Some(1),
        "only the album with a granted track counts"
    );

    // The count is the viewer's, not the server's.
    let unrestricted =
        counts_by_artist_ids_visible(&db.pool, std::slice::from_ref(&artist_id), None, None)
            .await
            .expect("unrestricted");
    assert_eq!(unrestricted.get(&artist_id).copied(), Some(2));

    // Empty input short-circuits without a query.
    assert!(
        counts_by_artist_ids_visible(&db.pool, &[], None, Some(&allowed))
            .await
            .expect("empty input")
            .is_empty()
    );
}

#[tokio::test]
async fn visible_album_reads_respect_the_content_ceiling() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;
    let artist_id = seed_artist(&db.handle).await;
    let album = seed_album_with_track_rated(
        &db,
        &artist_id,
        "Loud Album",
        2000,
        &lib.id,
        "/music/loud/01.flac",
        Some("R"),
    )
    .await;
    let allowed = [lib.id.clone()];

    assert_eq!(
        find_by_artist_id_visible(
            &db.pool,
            artist_id.clone(),
            None,
            Some(&allowed),
            mariner_types::PageWindow::default()
        )
        .await
        .expect("unrestricted")
        .len(),
        1
    );

    let pg13 = ContentRestriction::from_max_rating("PG-13");
    assert!(
        find_by_artist_id_visible(
            &db.pool,
            artist_id,
            Some(&pg13),
            Some(&allowed),
            mariner_types::PageWindow::default()
        )
        .await
        .expect("restricted")
        .is_empty(),
        "an album whose only track exceeds the ceiling must not be listed"
    );
    let err = find_by_id_visible(&db.pool, album, Some(&pg13), Some(&allowed))
        .await
        .expect_err("an over-restricted album does not exist to this viewer");
    assert!(matches!(err, ModelError::AlbumNotFound(_)));
}
