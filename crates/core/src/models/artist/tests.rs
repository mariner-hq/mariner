use crate::models::error::ModelError;
use uuid::Uuid;

use super::*;
use crate::domain::ArtistId;
use crate::test_support;

fn now() -> i64 {
    test_support::now_secs()
}

#[tokio::test]
async fn insert_and_query_artist() {
    let pool = test_support::test_pool().await;
    let t = now();

    let artist = insert(
        &pool,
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
    let pool = test_support::test_pool().await;
    let t = now();

    insert(
        &pool,
        &NewArtist::builder()
            .name("Miles Davis")
            .provider_id(None)
            .provider(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewArtist"),
    )
    .await
    .expect("insert artist");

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
    let pool = test_support::test_pool().await;
    let t = now();

    let artist = insert(
        &pool,
        &NewArtist::builder()
            .name("Nirvana")
            .provider_id(None)
            .provider(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewArtist"),
    )
    .await
    .expect("insert artist");

    delete(&pool, artist.id.clone())
        .await
        .expect("delete should succeed");

    let err = find_by_id(&pool, artist.id)
        .await
        .expect_err("should be gone");
    assert!(matches!(&err, ModelError::ArtistNotFound(_)));
}

#[tokio::test]
async fn delete_nonexistent_artist_is_noop() {
    let pool = test_support::test_pool().await;
    delete(&pool, ArtistId::new())
        .await
        .expect("delete of missing id should be Ok");
}

#[tokio::test]
async fn delete_artist_with_albums_fails() {
    let pool = test_support::test_pool().await;
    let t = now();

    let artist = insert(
        &pool,
        &NewArtist::builder()
            .name("Portishead")
            .provider_id(None)
            .provider(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewArtist"),
    )
    .await
    .expect("insert artist");

    // Insert an album under the artist.
    let _album = crate::models::album::insert_via_pool(
        &pool,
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

    // Attempt to delete the artist — should fail with FK constraint.
    let err = delete(&pool, artist.id.clone())
        .await
        .expect_err("delete should fail");

    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("foreign") || msg.contains("constraint"),
        "expected foreign key constraint error, got: {err}"
    );

    // The artist should still exist.
    let found = find_by_id(&pool, artist.id)
        .await
        .expect("artist still exists");
    assert_eq!(found.name, "Portishead");
}
