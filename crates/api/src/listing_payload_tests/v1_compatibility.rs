//! Released v1 responses and their opt-in page counterparts.

use super::*;

#[tokio::test]
async fn v050_arrays_and_opt_in_pages_agree_for_the_same_viewer() {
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
        let legacy = get_ok(&app, &format!("/api/v1/{path}"), token).await;
        assert!(legacy.is_array(), "{path} must decode as a v0.5 array");
        let page = get_ok(&app, &format!("/api/v1/{path}/page"), token).await;
        assert_eq!(page["items"], legacy, "{path}");
        assert_eq!(page["offset"], 0);
        assert_eq!(page["limit"], 20);
        assert_eq!(page["has_more"], false);
    }
}

#[tokio::test]
async fn artist_embeds_every_album_unless_the_client_requests_a_window() {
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
    assert_eq!(detail["albums"], albums);
    assert_eq!(albums.as_array().unwrap().len(), 21);
    let last = get_ok(&app, &format!("{path}?offset=20"), token).await;
    assert_eq!(last["artist"]["album_count"], 21);
    assert_eq!(last["albums"], json!([albums[20]]));
}

#[tokio::test]
async fn legacy_sessions_are_complete_beyond_the_page_limit() {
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
    let all = get_ok(&app, "/api/v1/me/sessions", token).await;
    let rows = all.as_array().expect("legacy array");
    assert_eq!(rows.len(), 22);
    let first = get_ok(&app, "/api/v1/me/sessions/page", token).await;
    assert_eq!(first["items"], json!(&rows[..20]));
    assert_eq!(first["has_more"], true);
    let last = get_ok(&app, "/api/v1/me/sessions/page?offset=20", token).await;
    assert_eq!(last["items"], json!(&rows[20..]));
    assert_eq!(last["has_more"], false);
}
