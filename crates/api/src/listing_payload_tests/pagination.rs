//! Bounded v1 listings use the original routes.

use super::*;

#[tokio::test]
async fn v1_listings_return_bounded_pages_by_default() {
    let fixture = seed_fixture().await;
    let app = app(&fixture.state);
    let token = Some(fixture.token.as_str());
    for path in [
        "shows",
        "artists",
        &format!("artists/{}/albums", fixture.artist_id),
        "downloads",
        "admin/downloads",
        "sessions",
        "me/sessions",
    ] {
        let page = get_ok(&app, &format!("/api/v1/{path}"), token).await;
        assert!(page["items"].is_array(), "{path}");
        assert_eq!(page["offset"], 0);
        assert_eq!(page["limit"], 20);
        assert_eq!(page["has_more"], false);
    }
}

#[tokio::test]
async fn artist_embeds_the_same_bounded_page_as_its_album_listing() {
    let fixture = seed_fixture().await;
    let handle = &fixture._db.handle;
    let library =
        test_support::seed_library(handle, "Concerts", LibraryType::Music, "/concerts").await;
    let now = test_support::now_secs();
    for index in 1..=20 {
        let album = test_support::insert_album(
            handle,
            &mariner_core::NewAlbum::builder()
                .artist_id(fixture.artist_id.clone())
                .title(format!("Concert {index}"))
                .created_at(now)
                .updated_at(now)
                .build()
                .unwrap(),
        )
        .await
        .unwrap();
        test_support::seed_media_item_with(
            handle,
            &library.id,
            &format!("/concerts/{index}.flac"),
            SeedMediaItemOptions {
                album_id: Some(album.id),
                ..Default::default()
            },
        )
        .await;
    }
    let app = app(&fixture.state);
    let token = Some(fixture.token.as_str());
    let path = format!("/api/v1/artists/{}", fixture.artist_id);
    let detail = get_ok(&app, &path, token).await;
    let albums = get_ok(&app, &format!("{path}/albums"), token).await;
    assert_eq!(detail["albums"], albums["items"]);
    assert_eq!(detail["albums"].as_array().unwrap().len(), 20);
    assert_eq!(albums["has_more"], true);
    let last = get_ok(&app, &format!("{path}?offset=20"), token).await;
    assert_eq!(last["artist"]["album_count"], 21);
    let tail = get_ok(&app, &format!("{path}/albums?offset=20"), token).await;
    assert_eq!(last["albums"], tail["items"]);
    assert_eq!(last["albums"].as_array().unwrap().len(), 1);
    assert_eq!(tail["has_more"], false);
}

#[tokio::test]
async fn session_pages_cover_the_complete_ordered_listing() {
    let fixture = seed_fixture().await;
    for _ in 0..21 {
        fixture
            .state
            .auth_service
            .create_session(fixture.admin_id.clone())
            .await
            .unwrap();
    }
    let app = app(&fixture.state);
    let token = Some(fixture.token.as_str());
    let all = get_ok(&app, "/api/v1/me/sessions?limit=100", token).await;
    let rows = all["items"].as_array().expect("session items");
    assert_eq!(rows.len(), 22);
    let first = get_ok(&app, "/api/v1/me/sessions", token).await;
    assert_eq!(first["items"], json!(&rows[..20]));
    assert_eq!(first["has_more"], true);
    let last = get_ok(&app, "/api/v1/me/sessions?offset=20", token).await;
    assert_eq!(last["items"], json!(&rows[20..]));
    assert_eq!(last["has_more"], false);
}
