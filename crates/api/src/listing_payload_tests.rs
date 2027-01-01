//! Regression guard for listing payloads: listing surfaces carry summary cards
//! only (no TV season/episode subtrees, cast, crew, genres, trailers, or
//! companies), while detail reads keep the full collections.

use crate::test_helpers::{authenticated_test_state, body_json};
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use mariner_core::test_support::{self, SeedMediaItemOptions, TestDb};
use mariner_core::write_actor::{SqlValue, TableName, WritePriority};
use mariner_core::{
    AlbumId, ArtistId, GenreId, ItemId, Library, LibraryType, NewMediaItemCast, NewMediaItemCrew,
    NewMediaItemGenre, NewMediaMetadata, NewTvSeason, NewTvShow, PersonId, SeasonId, ShowId,
    UserId,
};
use serde_json::{Value, json};
use tower::util::ServiceExt;

const SHOW_TITLE: &str = "Example Show";
const MOVIE_TITLE: &str = "Example Movie";

fn app(state: &crate::AppState) -> Router {
    crate::routes::router().with_state(state.clone())
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("cookie", format!("mariner_session={token}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let request = builder
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .expect("request builds");
    let response = app.clone().oneshot(request).await.expect("router answers");
    let status = response.status();
    let body = if status == StatusCode::NO_CONTENT {
        Value::Null
    } else {
        body_json(response).await
    };
    (status, body)
}

async fn get_ok(app: &Router, uri: &str, token: Option<&str>) -> Value {
    let (status, body) = send(app, Method::GET, uri, token, None).await;
    assert_eq!(status, StatusCode::OK, "GET {uri}");
    body
}

async fn post_ok(app: &Router, uri: &str, token: &str, body: Value) -> Value {
    let (status, response) = send(app, Method::POST, uri, Some(token), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "POST {uri}");
    response
}

async fn post_created(app: &Router, uri: &str, token: &str, body: Value) -> Value {
    let (status, response) = send(app, Method::POST, uri, Some(token), Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "POST {uri}");
    response
}

mod v1_compatibility;

struct Fixture {
    state: crate::AppState,
    token: String,
    _db: TestDb,
    admin_id: UserId,
    movie_library: Library,
    tv_library: Library,
    movie_id: ItemId,
    show_id: ShowId,
    season_one_id: SeasonId,
    genre_id: GenreId,
    person_id: PersonId,
    album_id: AlbumId,
    artist_id: ArtistId,
}

async fn seed_fixture() -> Fixture {
    let (state, token, db) = authenticated_test_state().await;
    let admin_id = state
        .user_service
        .find_by_username("admin")
        .await
        .expect("seeded admin")
        .id;
    let t = test_support::now_secs();

    let tv_library = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: tv_library.id.clone(),
            title: SHOW_TITLE.to_owned(),
            provider_id: Some("test-show".to_owned()),
            provider: Some("test".to_owned()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed show");
    db.handle
        .update(
            WritePriority::Low,
            TableName::TvShows,
            vec!["poster_url", "backdrop_url"],
            vec![
                SqlValue::text("https://art.example/show-poster.jpg"),
                SqlValue::text("https://art.example/show-backdrop.jpg"),
            ],
            vec!["id"],
            vec![SqlValue::text(show.id.to_string())],
        )
        .await
        .expect("give the show art");
    let season_one = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: Some("test-s1".to_owned()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed season 1");
    let season_two = test_support::insert_tv_season(
        &db.handle,
        &NewTvSeason {
            show_id: show.id.clone(),
            season_number: 2,
            provider_id: Some("test-s2".to_owned()),
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("seed season 2");

    let mut episode_ids = Vec::new();
    for (season_number, season_id, episode_number, title) in [
        (1, &season_one.id, 1, "Episode One"),
        (1, &season_one.id, 2, "Episode Two"),
        (2, &season_two.id, 1, "Season Two Episode One"),
    ] {
        let episode = test_support::seed_media_item_with(
            &db.handle,
            &tv_library.id,
            &format!("/tv/example-show/s{season_number:02}e{episode_number:02}.mkv"),
            SeedMediaItemOptions {
                season_id: Some(season_id.clone()),
                episode_number: Some(episode_number),
                ..Default::default()
            },
        )
        .await;
        test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(episode.id.clone())
                .title(title.to_owned())
                .year(Some(2024))
                .runtime(Some(45))
                .overview(Some("Episode overview".to_owned()))
                .poster_url(Some("https://art.example/episode-poster.jpg".to_owned()))
                .backdrop_url(Some("https://art.example/episode-backdrop.jpg".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid episode metadata"),
        )
        .await
        .expect("seed episode metadata");
        episode_ids.push(episode.id);
    }

    let person = test_support::seed_person(&db.handle, "Example Actor").await;
    let genre = test_support::seed_genre(&db.handle, "Drama").await;
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: episode_ids[0].clone(),
            person_id: person.id.clone(),
            character_name: Some("Lead".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit episode cast");
    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: episode_ids[0].clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("credit episode crew");
    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: episode_ids[0].clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag episode genre");

    let movie_library =
        test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let movie =
        test_support::seed_media_item(&db.handle, &movie_library.id, "/movies/example.mkv").await;
    test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(movie.id.clone())
            .title(MOVIE_TITLE.to_owned())
            .year(Some(2023))
            .runtime(Some(120))
            .overview(Some("Movie overview".to_owned()))
            .poster_url(Some("https://art.example/movie-poster.jpg".to_owned()))
            .backdrop_url(Some("https://art.example/movie-backdrop.jpg".to_owned()))
            .content_rating(Some("PG-13".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid movie metadata"),
    )
    .await
    .expect("seed movie metadata");
    test_support::credit_as_cast(
        &db.handle,
        &NewMediaItemCast {
            media_item_id: movie.id.clone(),
            person_id: person.id.clone(),
            character_name: Some("Star".to_owned()),
            billing_order: Some(1),
            created_at: t,
        },
    )
    .await
    .expect("credit movie cast");
    test_support::credit_as_crew(
        &db.handle,
        &NewMediaItemCrew {
            media_item_id: movie.id.clone(),
            person_id: person.id.clone(),
            job: "Director".to_owned(),
            created_at: t,
        },
    )
    .await
    .expect("credit movie crew");
    test_support::tag_genre(
        &db.handle,
        &NewMediaItemGenre {
            media_item_id: movie.id.clone(),
            genre_id: genre.id.clone(),
            created_at: t,
        },
    )
    .await
    .expect("tag movie genre");

    let music_library =
        test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;
    let album = test_support::seed_album(&db.handle, "Example Album").await;
    let track = test_support::seed_media_item_with(
        &db.handle,
        &music_library.id,
        "/music/example-album/01-example-track.flac",
        SeedMediaItemOptions {
            album_id: Some(album.id.clone()),
            track_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    test_support::insert_media_metadata(
        &db.handle,
        &NewMediaMetadata::builder()
            .media_item_id(track.id.clone())
            .title("Example Track".to_owned())
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid track metadata"),
    )
    .await
    .expect("seed track metadata");

    test_support::seed_user_favorite(&db.handle, &db.pool, &admin_id, &movie.id).await;
    state
        .playback_service
        .update_position(
            admin_id.clone(),
            episode_ids[0].clone(),
            960.0,
            1000.0,
            true,
            None,
        )
        .await
        .expect("finish episode one");
    state
        .playback_service
        .update_position(
            admin_id.clone(),
            episode_ids[2].clone(),
            300.0,
            1000.0,
            true,
            None,
        )
        .await
        .expect("start season two");

    Fixture {
        state,
        token,
        _db: db,
        admin_id,
        movie_library,
        tv_library,
        movie_id: movie.id,
        show_id: show.id,
        season_one_id: season_one.id,
        genre_id: genre.id,
        person_id: person.id,
        album_id: album.id,
        artist_id: album.artist_id,
    }
}

fn assert_no_detail_collections(value: &Value, context: &str) {
    for field in ["cast", "crew", "genres", "trailers", "companies"] {
        assert!(
            value.get(field).is_none(),
            "{context}: listing summary must omit `{field}`"
        );
    }
    assert!(
        value.get("seasons").is_none(),
        "{context}: listing summary must omit the seasons subtree"
    );
    assert!(
        value.get("episodes").is_none(),
        "{context}: listing summary must omit episodes"
    );
}

fn assert_summary_item(item: &Value, context: &str) {
    assert!(
        item.is_object(),
        "{context}: expected an item summary object"
    );
    assert_no_detail_collections(item, context);
}

fn assert_show_summary(show: &Value, context: &str) {
    assert!(
        show.is_object(),
        "{context}: expected a show summary object"
    );
    assert_no_detail_collections(show, context);
}

fn assert_library_entry(entry: &Value, context: &str, expected_show_episode_count: i64) {
    match entry["kind"].as_str().expect("entry kind") {
        "tv" => {
            assert!(
                entry.get("seasons").is_none(),
                "{context}: TV entry must omit the seasons subtree"
            );
            assert_eq!(
                entry["episode_count"], expected_show_episode_count,
                "{context}: TV entry carries the total episode count"
            );
            assert_show_summary(&entry["show"], context);
        }
        "movie" | "music" => assert_summary_item(&entry["item"], context),
        other => panic!("{context}: unexpected entry kind `{other}`"),
    }
}

fn assert_page_entries(
    page: &Value,
    context: &str,
    expected_show_episode_count: i64,
) -> Vec<Value> {
    let entries = page["items"].as_array().expect("items array");
    for entry in entries {
        assert_library_entry(entry, context, expected_show_episode_count);
    }
    entries.clone()
}

#[tokio::test]
async fn listing_endpoints_return_summaries_and_details_keep_collections() {
    let fixture = seed_fixture().await;
    let app = app(&fixture.state);
    let token = &fixture.token;

    let collection = post_created(
        &app,
        "/api/v1/collections",
        token,
        json!({ "name": "Favorites" }),
    )
    .await;
    let collection_id = collection["id"].as_str().expect("collection id");
    for body in [
        json!({ "show_id": fixture.show_id.to_string() }),
        json!({ "media_item_id": fixture.movie_id.to_string() }),
    ] {
        let (status, _) = send(
            &app,
            Method::POST,
            &format!("/api/v1/collections/{collection_id}/items"),
            Some(token),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }

    let playlist =
        test_support::seed_smart_playlist(&fixture._db.handle, "Everything", &fixture.admin_id)
            .await;
    let share_token = test_support::seed_share_token_library(
        &fixture._db.handle,
        &fixture.tv_library.id,
        &fixture.admin_id,
    )
    .await;
    let item_share_token = test_support::seed_share_token_item(
        &fixture._db.handle,
        &fixture.movie_id,
        &fixture.admin_id,
    )
    .await;

    // Home feed: every tagged entry and flat rail is card-sized.
    let home = get_ok(&app, "/api/v1/home", Some(token)).await;
    let mut home_entries = Vec::new();
    for entry in home["featured"].as_array().expect("featured") {
        assert_library_entry(entry, "home.featured", 3);
        home_entries.push(entry.clone());
    }
    for row in home["recently_added"].as_array().expect("recently_added") {
        for entry in row["recently_added"].as_array().expect("row entries") {
            assert_library_entry(entry, "home.recently_added", 3);
            home_entries.push(entry.clone());
        }
    }
    assert!(
        home_entries.iter().any(
            |entry| entry["kind"] == "tv" && entry["show"]["id"] == fixture.show_id.to_string()
        ),
        "home exposes the TV show as a summary entry"
    );
    for rail in ["continue_watching", "up_next", "favorites"] {
        let items = home[rail].as_array().expect("flat rail");
        assert!(
            !items.is_empty(),
            "home.{rail} should be populated by the fixture"
        );
        for item in items {
            assert_summary_item(item, &format!("home.{rail}"));
        }
    }

    // Library, genre, person, collection, all, smart-playlist, search, and show listings.
    let tv_page = get_ok(
        &app,
        &format!("/api/v1/libraries/{}/items", fixture.tv_library.id),
        Some(token),
    )
    .await;
    let tv_entries = assert_page_entries(&tv_page, "libraries/tv/items", 3);
    assert_eq!(tv_entries.len(), 1);
    let movie_page = get_ok(
        &app,
        &format!("/api/v1/libraries/{}/items", fixture.movie_library.id),
        Some(token),
    )
    .await;
    let movie_entries = assert_page_entries(&movie_page, "libraries/movies/items", 3);
    assert_eq!(movie_entries.len(), 1);

    for (scope, label) in [
        (json!({"kind": "all"}), "browse/all"),
        (
            json!({"kind": "library", "id": fixture.tv_library.id.to_string()}),
            "browse/library",
        ),
        (
            json!({"kind": "genre", "id": fixture.genre_id.to_string()}),
            "browse/genre",
        ),
        (
            json!({"kind": "person", "id": fixture.person_id.to_string()}),
            "browse/person",
        ),
        (
            json!({"kind": "collection", "id": collection_id}),
            "browse/collection",
        ),
    ] {
        let page = post_ok(
            &app,
            "/api/v1/browse",
            token,
            json!({ "scope": scope, "limit": 24 }),
        )
        .await;
        let entries = assert_page_entries(&page, label, 3);
        assert!(!entries.is_empty(), "{label} should return entries");
    }

    let genre_page = get_ok(
        &app,
        &format!("/api/v1/genres/{}/items?limit=24", fixture.genre_id),
        Some(token),
    )
    .await;
    let genre_entries = assert_page_entries(&genre_page, "genres/items", 3);
    assert!(genre_entries.iter().any(|e| e["kind"] == "tv"));

    let credits_page = get_ok(
        &app,
        &format!("/api/v1/people/{}/credits?limit=24", fixture.person_id),
        Some(token),
    )
    .await;
    let credit_entries = assert_page_entries(&credits_page, "people/credits", 3);
    assert!(credit_entries.iter().any(|e| e["kind"] == "tv"));
    assert!(credit_entries.iter().any(|e| e["kind"] == "movie"));

    let collection_page = get_ok(
        &app,
        &format!("/api/v1/collections/{collection_id}/items?limit=24"),
        Some(token),
    )
    .await;
    let collection_entries = assert_page_entries(&collection_page, "collections/items", 3);
    assert!(collection_entries.iter().any(|e| e["kind"] == "tv"));
    assert!(collection_entries.iter().any(|e| e["kind"] == "movie"));

    let playlist_page = get_ok(
        &app,
        &format!("/api/v1/smart-playlists/{}/items?limit=24", playlist.id),
        Some(token),
    )
    .await;
    assert_page_entries(&playlist_page, "smart-playlists/items", 3);

    let search_page = get_ok(&app, "/api/v1/search?q=Example&limit=24", Some(token)).await;
    let search_entries = assert_page_entries(&search_page, "search", 3);
    assert!(search_entries.iter().any(|e| e["kind"] == "tv"));

    let shows = get_ok(
        &app,
        &format!("/api/v1/shows/page?library_id={}", fixture.tv_library.id),
        Some(token),
    )
    .await;
    assert_eq!(shows["offset"], 0);
    assert_eq!(shows["limit"], 20);
    let shows = shows["items"].as_array().expect("show summaries");
    let show_summary = shows
        .iter()
        .find(|show| show["id"] == fixture.show_id.to_string())
        .expect("seeded show listed");
    assert_show_summary(show_summary, "shows");

    // Flat episode/favorites/playback and music listings.
    let show_items = get_ok(
        &app,
        &format!("/api/v1/shows/{}/items?limit=24", fixture.show_id),
        Some(token),
    )
    .await;
    let show_episodes = show_items["items"].as_array().expect("show items");
    assert_eq!(show_episodes.len(), 3);
    for item in show_episodes {
        assert_summary_item(item, "shows/items");
    }
    let season_items = get_ok(
        &app,
        &format!("/api/v1/seasons/{}/items?limit=24", fixture.season_one_id),
        Some(token),
    )
    .await;
    let season_episodes = season_items["items"].as_array().expect("season items");
    assert_eq!(season_episodes.len(), 2);
    for item in season_episodes {
        assert_summary_item(item, "seasons/items");
    }

    let continue_watching = get_ok(&app, "/api/v1/continue-watching", Some(token)).await;
    let continue_watching = continue_watching
        .as_array()
        .expect("continue watching array");
    assert_eq!(continue_watching.len(), 1);
    assert_summary_item(&continue_watching[0], "continue-watching");

    let favorites = get_ok(&app, "/api/v1/favorites", Some(token)).await;
    let favorites = favorites["items"].as_array().expect("favorites items");
    assert_eq!(favorites.len(), 1);
    assert_summary_item(&favorites[0], "favorites");

    let browse_favorites = post_ok(
        &app,
        "/api/v1/browse/favorites",
        token,
        json!({ "scope": { "kind": "favorites" }, "limit": 24 }),
    )
    .await;
    let browse_favorites = browse_favorites["items"]
        .as_array()
        .expect("browse favorites");
    assert_eq!(browse_favorites.len(), 1);
    assert_summary_item(&browse_favorites[0], "browse/favorites");

    for uri in [
        format!("/api/v1/albums/{}/items?limit=24", fixture.album_id),
        format!("/api/v1/artists/{}/items?limit=24", fixture.artist_id),
    ] {
        let page = get_ok(&app, &uri, Some(token)).await;
        let items = page["items"].as_array().expect("music items");
        assert_eq!(items.len(), 1, "{uri}");
        assert_summary_item(&items[0], &uri);
    }

    // Guest listings are card-sized too; guest single-item detail stays full.
    let share_items = get_ok(
        &app,
        &format!("/api/v1/share/{}/items", share_token.token),
        None,
    )
    .await;
    let shared_entries = assert_page_entries(&share_items, "share/items", 3);
    assert!(shared_entries.iter().any(|e| e["kind"] == "tv"));

    let share_search = get_ok(
        &app,
        &format!("/api/v1/share/{}/items?q=Example", share_token.token),
        None,
    )
    .await;
    assert_page_entries(&share_search, "share/items?q", 3);

    let guest_season_items = get_ok(
        &app,
        &format!(
            "/api/v1/share/{}/seasons/{}/items?limit=24",
            share_token.token, fixture.season_one_id
        ),
        None,
    )
    .await;
    let guest_episodes = guest_season_items["items"]
        .as_array()
        .expect("guest season items");
    assert_eq!(guest_episodes.len(), 2);
    for item in guest_episodes {
        assert_summary_item(item, "share/seasons/items");
    }

    // Detail endpoints retain the full collections.
    let movie_detail = get_ok(
        &app,
        &format!("/api/v1/items/{}", fixture.movie_id),
        Some(token),
    )
    .await;
    for field in ["cast", "crew", "genres", "trailers", "companies"] {
        assert!(
            movie_detail[field].is_array(),
            "item detail must keep `{field}` as an array"
        );
    }
    assert!(!movie_detail["cast"].as_array().unwrap().is_empty());
    assert!(!movie_detail["crew"].as_array().unwrap().is_empty());
    assert!(!movie_detail["genres"].as_array().unwrap().is_empty());

    let show_detail = get_ok(
        &app,
        &format!("/api/v1/shows/{}", fixture.show_id),
        Some(token),
    )
    .await;
    assert!(
        show_detail["cast"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );
    assert!(
        show_detail["crew"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );
    assert!(show_detail["seasons"].is_array());

    let season_detail = get_ok(
        &app,
        &format!("/api/v1/seasons/{}", fixture.season_one_id),
        Some(token),
    )
    .await;
    assert!(
        season_detail["cast"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );
    assert!(
        season_detail["crew"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );

    let guest_item_detail = get_ok(
        &app,
        &format!(
            "/api/v1/share/{}/items/{}",
            item_share_token.token, fixture.movie_id
        ),
        None,
    )
    .await;
    assert!(guest_item_detail["cast"].is_array());
    assert!(guest_item_detail["crew"].is_array());
}

#[test]
fn representative_listing_page_and_home_envelope_stay_under_budget() {
    use crate::routes::dto::{
        HomeLibraryRowResponse, HomeResponse, ItemSummaryResponse, LibraryItemResponse,
        LibraryResponse, PaginatedLibraryItemsResponse, ShowSummaryResponse,
    };
    use mariner_core::{Library, LibraryType, MediaItem, TvShow};

    let show = ShowSummaryResponse::from_show(&TvShow {
        id: ShowId::new(),
        library_id: mariner_core::LibraryId::new(),
        title: "A Representative Show With A Reasonably Long Title".to_owned(),
        provider_id: Some("tmdb-12345".to_owned()),
        provider: Some("tmdb".to_owned()),
        poster_url: Some("https://art.example/poster.jpg".to_owned()),
        backdrop_url: Some("https://art.example/backdrop.jpg".to_owned()),
        overview: Some("A representative overview paragraph for a show card. ".repeat(6)),
        year: Some(2024),
        content_rating: Some("TV-14".to_owned()),
        status: Some("Returning Series".to_owned()),
        original_language: Some("en".to_owned()),
        original_country: Some("US".to_owned()),
        original_network: Some("Example Network".to_owned()),
        first_aired: Some(1_700_000_000),
        last_aired: Some(1_710_000_000),
        next_aired: Some(1_720_000_000),
        average_runtime: Some(45),
        score: Some(8.1),
        mariner_score: Some(81.0),
        mariner_popularity: Some(72.0),
        created_at: 1_700_000_000,
        updated_at: 1_710_000_000,
    });
    let movie = {
        let mut item = ItemSummaryResponse::from_item(
            &MediaItem {
                id: ItemId::new(),
                library_id: mariner_core::LibraryId::new(),
                path: "/media/movies/representative.mkv".to_owned(),
                size: 2_000_000_000,
                mtime: 1_700_000_000,
                missing_since: None,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: 1_700_000_000,
                updated_at: 1_710_000_000,
            },
            None,
        );
        item.title = Some("A Representative Movie With A Reasonably Long Title".to_owned());
        item.year = Some(2024);
        item.runtime = Some(120);
        item.overview = Some("A representative overview paragraph for a movie card. ".repeat(6));
        item.poster_url = Some("/api/v1/items/representative/images/poster".to_owned());
        item.backdrop_url = Some("/api/v1/items/representative/images/backdrop".to_owned());
        item.content_rating = Some("PG-13".to_owned());
        item.favorited = true;
        item
    };

    let mut entries = Vec::new();
    for index in 0..24 {
        if index % 2 == 0 {
            entries.push(LibraryItemResponse::Tv {
                show: ShowSummaryResponse {
                    id: format!("show-{index}"),
                    library_id: show.library_id.clone(),
                    title: format!("{SHOW_TITLE} {index}"),
                    provider_id: show.provider_id.clone(),
                    provider: show.provider.clone(),
                    needs_review: false,
                    poster_url: show.poster_url.clone(),
                    backdrop_url: show.backdrop_url.clone(),
                    overview: show.overview.clone(),
                    year: show.year,
                    content_rating: show.content_rating.clone(),
                    status: show.status.clone(),
                    original_language: show.original_language.clone(),
                    original_country: show.original_country.clone(),
                    original_network: show.original_network.clone(),
                    score: show.score,
                    mariner_score: show.mariner_score,
                    mariner_popularity: show.mariner_popularity,
                    first_aired: show.first_aired,
                    last_aired: show.last_aired,
                    next_aired: show.next_aired,
                    average_runtime: show.average_runtime,
                    created_at: show.created_at,
                    updated_at: show.updated_at,
                },
                episode_count: 120,
            });
        } else {
            entries.push(LibraryItemResponse::Movie {
                item: ItemSummaryResponse {
                    id: format!("movie-{index}"),
                    title: Some(format!("{MOVIE_TITLE} {index}")),
                    ..ItemSummaryResponse::from_item(
                        &MediaItem {
                            id: ItemId::new(),
                            library_id: mariner_core::LibraryId::new(),
                            path: format!("/media/movies/representative-{index}.mkv"),
                            size: 2_000_000_000,
                            mtime: 1_700_000_000,
                            missing_since: None,
                            season_id: None,
                            episode_number: None,
                            album_id: None,
                            track_number: None,
                            created_at: 1_700_000_000,
                            updated_at: 1_710_000_000,
                        },
                        None,
                    )
                },
            });
        }
    }
    let page = PaginatedLibraryItemsResponse {
        items: entries,
        total: 24,
        offset: 0,
        limit: 24,
        next_cursor: None,
    };
    let page_bytes = serde_json::to_vec(&page).expect("page serializes");
    assert!(
        page_bytes.len() < 500 * 1024,
        "24-entry listing page is {} bytes",
        page_bytes.len()
    );

    let library: Library = Library {
        id: mariner_core::LibraryId::new(),
        name: "Movies".to_owned(),
        r#type: LibraryType::Movie,
        path: "/media/movies".to_owned(),
        trickplay_enabled: true,
        language: None,
        last_scan_at: Some(1_700_000_000),
        scan_status: mariner_core::ScanStatus::Idle,
        enrichment_status: mariner_core::PipelineStatus::Idle,
        enrichment_done: 0,
        enrichment_total: 0,
        enrichment_failed: 0,
        enrichment_episodes_written: 0,
        probe_status: mariner_core::PipelineStatus::Idle,
        probe_done: 0,
        probe_total: 0,
        probe_failed: 0,
        created_at: 1_600_000_000,
        updated_at: 1_700_000_000,
    };
    let library_response = LibraryResponse::from_library(&library, 24);
    let home = HomeResponse {
        libraries: vec![library_response.clone()],
        featured: vec![LibraryItemResponse::Tv {
            show: show.clone(),
            episode_count: 120,
        }],
        continue_watching: vec![movie.clone()],
        up_next: vec![movie.clone()],
        favorites: vec![movie.clone()],
        recently_added: vec![HomeLibraryRowResponse::from_parts(
            library_response,
            vec![
                LibraryItemResponse::Movie {
                    item: movie.clone(),
                },
                LibraryItemResponse::Tv {
                    show,
                    episode_count: 120,
                },
            ],
        )],
    };
    let home_bytes = serde_json::to_vec(&home).expect("home serializes");
    assert!(
        home_bytes.len() < 500 * 1024,
        "representative home envelope is {} bytes",
        home_bytes.len()
    );
}
