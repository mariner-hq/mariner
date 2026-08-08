use crate::models::error::ModelError;
use uuid::Uuid;

use super::*;
use crate::domain::{AlbumId, ArtistId};
use crate::models::{artist, NewArtist};
use crate::test_support;

fn now() -> i64 {
    test_support::now_secs()
}

async fn seed_artist(pool: &sqlx::SqlitePool) -> ArtistId {
    let t = now();
    let a = artist::insert(
        pool,
        &NewArtist::builder()
            .name("Radiohead")
            .provider_id(None)
            .provider(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewArtist"),
    )
    .await
    .expect("seed artist");
    a.id
}

#[tokio::test]
async fn insert_and_query_album() {
    let pool = test_support::test_pool().await;
    let t = now();
    let artist_id = seed_artist(&pool).await;

    let album = insert_via_pool(
        &pool,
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
    let pool = test_support::test_pool().await;
    let t = now();
    let artist_id = seed_artist(&pool).await;

    insert_via_pool(
        &pool,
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

    insert_via_pool(
        &pool,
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
    let pool = test_support::test_pool().await;
    let artist_id = seed_artist(&pool).await;

    let albums = find_by_artist_id(&pool, artist_id)
        .await
        .expect("find_by_artist_id");
    assert!(albums.is_empty());
}

#[tokio::test]
async fn delete_album_succeeds_when_no_media_items() {
    let pool = test_support::test_pool().await;
    let t = now();
    let artist_id = seed_artist(&pool).await;

    let album = insert_via_pool(
        &pool,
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

    delete(&pool, album.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&pool, album.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::AlbumNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_album_is_noop() {
    let pool = test_support::test_pool().await;
    delete(&pool, AlbumId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_album_with_linked_media_items_fails() {
    let pool = test_support::test_pool().await;
    let t = now();
    let artist_id = seed_artist(&pool).await;

    // Seed a library for the media item.
    let lib = crate::models::library::insert(
        &pool,
        &crate::models::NewLibrary {
            name: "Music".to_owned(),
            r#type: crate::models::LibraryType::Music,
            path: String::new(),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed library");

    let album = insert_via_pool(
        &pool,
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

    // Link a media item to the album.
    let _item = crate::models::media_item::insert(
        &pool,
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

    // Attempt to delete the album — should fail with FK constraint.
    let err = delete(&pool, album.id.clone())
        .await
        .expect_err("delete should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );

    // The album should still exist.
    let found = find_by_id(&pool, album.id)
        .await
        .expect("album still exists");
    assert_eq!(found.title, "Kid A");
}
