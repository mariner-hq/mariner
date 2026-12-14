//! Global search over local scanned/cached data — never a live provider
//! query. Matches effective metadata titles and cast/crew names.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::SearchResponse;
use crate::routes::pagination::{PaginationParams, clamp_pagination};
use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the search resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/search", get(global_search))
}

/// Maximum search-query length. The query is free-form user text that feeds
/// a `MATCH` and (on a miss) a per-bigram fuzzy lookup; without a bound a very
/// long token would build an outsized SQL statement and rerank.
const MAX_SEARCH_QUERY_LEN: usize = 256;

/// Query parameters for the search endpoint.
#[derive(Debug, Deserialize)]
pub struct SearchParams {
    /// The search query — matched as a substring against effective metadata titles.
    pub q: String,
    /// Optional media type filter (e.g. "movie", "tv", "music").
    /// When omitted, all types are searched.
    pub r#type: Option<String>,
    #[serde(default)]
    pub unmatched: bool,
    /// Number of items to skip (default: 0).
    pub offset: Option<i64>,
    /// Maximum items to return (default: 20, max: 100).
    pub limit: Option<i64>,
}

/// Search media items by title or person-name substring.
///
/// Searches across all libraries, matching against effective metadata titles
/// (not raw filenames) or any cast/crew member whose name contains the query.
/// Optionally filtered by media type.
///
/// Returns paginated items ordered by title, plus a capped list of people
/// whose names match (never character/role names). An empty search query
/// returns an empty result — it is not an error.
#[utoipa::path(
    get,
    path = "/api/v1/search",
    params(
        ("q" = String, Query, description = "Ranked full-text query over effective titles/overviews and cast/crew names (max 256 chars)"),
        ("type" = Option<String>, Query, description = "Optional media type filter (e.g. 'movie', 'tv', 'music')"),
        ("unmatched" = Option<bool>, Query, description = "Only media without a provider, poster or backdrop"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated search results with effective metadata, plus name-matched people", body = SearchResponse),
        (status = 422, description = "Search query is too long", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "search"
)]
pub async fn global_search(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(params): Query<SearchParams>,
) -> Result<Json<SearchResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(PaginationParams {
        offset: params.offset,
        limit: params.limit,
    });
    if params.q.chars().count() > MAX_SEARCH_QUERY_LEN {
        return Err(ApiError::UnprocessableEntity(
            "search query is too long".to_owned(),
        ));
    }
    let media_type = params.r#type.as_deref();
    let viewer = auth.viewer(&state.library_service).await?;

    let result = state
        .search_service
        .search(
            &params.q,
            media_type,
            params.unmatched,
            offset,
            limit,
            &viewer,
        )
        .await?;
    Ok(Json(SearchResponse::from_result(result)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::body_json;
    use crate::test_helpers::standard_user_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::LibraryId;
    use mariner_core::LibraryType;
    use mariner_core::NewMediaMetadata;
    use mariner_core::test_support::{
        SeedMediaItemOptions, credit_as_cast, credit_as_crew, now_secs, seed_media_item_with,
        seed_person, test_db,
    };
    use mariner_core::write_actor::WriteActorHandle;
    use mariner_core::{NewMediaItemCast, NewMediaItemCrew};
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    /// Seed a media item with metadata in the given library for testing.
    async fn seed_item_in_library(
        handle: &WriteActorHandle,
        _pool: &SqlitePool,
        lib_id: LibraryId,
        title: &str,
        year: Option<i64>,
        path: &str,
    ) -> mariner_core::MediaItem {
        let t = now_secs();

        let item = seed_media_item_with(
            handle,
            &lib_id,
            path,
            SeedMediaItemOptions {
                size: 1_000_000_000,
                ..Default::default()
            },
        )
        .await;

        mariner_core::test_support::insert_media_metadata(
            handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title(title.to_owned())
                .year(year)
                .runtime(Some(120))
                .overview(None)
                .poster_url(None)
                .provider_id(None)
                .provider(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");

        item
    }

    /// Create a movie library for testing.
    async fn seed_movie_library(handle: &WriteActorHandle) -> mariner_core::Library {
        let t = now_secs();
        mariner_core::test_support::seed_library(
            handle,
            &format!("Movies {}", t),
            LibraryType::Movie,
            "",
        )
        .await
    }

    #[tokio::test]
    async fn unmatched_search_filters_media_before_counting() {
        use mariner_core::test_support::{seed_library, seed_tv_show};
        use mariner_core::write_actor::{SqlValue, TableName, WritePriority};
        let db = test_db().await;
        let movies = seed_movie_library(&db.handle).await;
        let tv = seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
        let unmatched_movie = seed_item_in_library(
            &db.handle,
            &db.pool,
            movies.id.clone(),
            "Example Movie",
            None,
            "/movies/example.mkv",
        )
        .await;
        let matched_movie = seed_item_in_library(
            &db.handle,
            &db.pool,
            movies.id.clone(),
            "Example Matched Movie",
            None,
            "/movies/example_matched.mkv",
        )
        .await;
        db.handle
            .update(
                WritePriority::Low,
                TableName::MediaMetadata,
                vec!["provider", "poster_url"],
                vec![
                    SqlValue::text("tmdb"),
                    SqlValue::text("https://art.example/matched.jpg"),
                ],
                vec!["media_item_id"],
                vec![SqlValue::text(matched_movie.id.to_string())],
            )
            .await
            .unwrap();
        let person = seed_person(&db.handle, "Example Person").await;
        credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: matched_movie.id.clone(),
                person_id: person.id,
                character_name: Some("Self".to_owned()),
                billing_order: Some(1),
                created_at: now_secs(),
            },
        )
        .await
        .unwrap();
        seed_tv_show(&db.handle, &tv.id, "Example Series", None).await;
        let matched = seed_tv_show(&db.handle, &tv.id, "Example Matched", None).await;
        db.handle
            .update(
                WritePriority::Low,
                TableName::TvShows,
                vec!["provider"],
                vec![SqlValue::text("tvdb")],
                vec!["id"],
                vec![SqlValue::text(matched.id.to_string())],
            )
            .await
            .unwrap();
        let (state, token) = standard_user_state(&db, &[movies.id, tv.id], None).await;
        let res = router()
            .with_state(state)
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example&unmatched=true")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 2);
        let rows = body["items"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|row| row["kind"] == "movie"));
        assert!(rows.iter().any(|row| row["kind"] == "tv"));
        let ids: Vec<&str> = rows
            .iter()
            .filter_map(|row| row["item"]["id"].as_str())
            .collect();
        assert!(ids.contains(&unmatched_movie.id.to_string().as_str()));
        assert!(
            !ids.contains(&matched_movie.id.to_string().as_str()),
            "a matching item with a provider and artwork must be excluded"
        );
        assert!(
            body["people"].as_array().unwrap().is_empty(),
            "unmatched search suppresses people matches"
        );
    }

    #[tokio::test]
    async fn search_finds_matching_items_by_substring() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(2010),
            "/movies/example_title_1.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(2014),
            "/movies/example_title_2.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(2008),
            "/movies/example_title_3.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(2020),
            "/movies/example_title_4.mkv",
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 4);
        assert_eq!(body["items"][0]["item"]["title"], "Example Title");
    }

    #[tokio::test]
    async fn search_returns_empty_list_when_no_match() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=zzzzznotfound")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 0);
        assert_eq!(body["items"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn search_empty_query_returns_empty_list() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 0);
        assert_eq!(body["items"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn search_filters_by_media_type() {
        let db = test_db().await;

        let movie_lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            movie_lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        let t = now_secs();
        let tv_lib =
            mariner_core::test_support::seed_library(&db.handle, "TV Shows", LibraryType::Tv, "")
                .await;

        let tv_item = seed_media_item_with(
            &db.handle,
            &tv_lib.id,
            "/tv/example_title_ep1.mkv",
            SeedMediaItemOptions {
                size: 500_000_000,
                ..Default::default()
            },
        )
        .await;

        mariner_core::test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(tv_item.id)
                .title("Example Title: The Series - Pilot".to_owned())
                .year(Some(2024))
                .runtime(Some(45))
                .overview(None)
                .poster_url(None)
                .provider_id(None)
                .provider(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed tv metadata");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example_title&type=movie")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1, "should find only movie results");
        assert_eq!(body["items"][0]["item"]["title"], "Example Title");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example_title")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 2, "no type filter finds all matches");

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example_title&type=tv")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1, "tv filter finds only tv results");
        assert_eq!(body["items"][0]["kind"], "movie");
        assert_eq!(
            body["items"][0]["item"]["title"],
            "Example Title: The Series - Pilot"
        );
    }

    #[tokio::test]
    async fn search_returns_empty_list_when_type_has_no_matches() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example_title&type=music")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 0);
        assert_eq!(body["items"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn search_paginates_results() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(1999),
            "/movies/example_title_1.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(2008),
            "/movies/example_title_2.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(1972),
            "/movies/example_title_3.mkv",
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example&limit=2")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 3);
        assert_eq!(body["items"].as_array().unwrap().len(), 2);
        assert_eq!(body["offset"], 0);
        assert_eq!(body["limit"], 2);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example&limit=2&offset=2")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 3);
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        assert_eq!(body["offset"], 2);
        assert_eq!(body["limit"], 2);
    }

    #[tokio::test]
    async fn search_case_insensitive_by_default() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        // SQLite LIKE is case-insensitive for ASCII by default
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=EXAMPLE")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["item"]["title"], "Example Title");
    }

    #[tokio::test]
    async fn search_returns_effective_metadata_with_items() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        let t = now_secs();

        let item = seed_media_item_with(
            &db.handle,
            &lib.id,
            "/movies/example_title.mkv",
            SeedMediaItemOptions {
                size: 2_000_000_000,
                ..Default::default()
            },
        )
        .await;

        mariner_core::test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Example Title".to_owned())
                .year(Some(2010))
                .runtime(Some(148))
                .overview(Some("A thief who steals corporate secrets...".to_owned()))
                .poster_url(None)
                .provider_id(Some("tmdb-27205".to_owned()))
                .provider(Some("tmdb".to_owned()))
                .release_date(Some("2010-07-16".to_owned()))
                .vote_average(Some(8.369))
                .vote_count(Some(35678))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example_title")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["kind"], "movie");
        let result = &body["items"][0]["item"];

        assert_eq!(result["id"], item.id.to_string());
        assert_eq!(result["path"], "/movies/example_title.mkv");
        assert_eq!(result["size"], 2_000_000_000);

        assert_eq!(result["title"], "Example Title");
        assert_eq!(result["year"], 2010);
        assert_eq!(result["runtime"], 148);
        assert_eq!(
            result["overview"],
            "A thief who steals corporate secrets..."
        );
        assert_eq!(result["provider_id"], "tmdb-27205");
        assert_eq!(result["provider"], "tmdb");
        assert_eq!(result["release_date"], "2010-07-16");
        assert!((result["vote_average"].as_f64().unwrap() - 8.369).abs() < 0.001);
        assert_eq!(result["vote_count"], 35678);
        assert!(!result["has_overrides"].as_bool().unwrap());
        assert!(result["genres"].is_array());
        assert!(result["cast"].is_array());
        assert!(result["crew"].is_array());
    }

    #[tokio::test]
    async fn search_returns_people_and_items_with_cast_matching_the_query() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        // The title does NOT contain the query — the match must come from cast.
        let item = seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(2021),
            "/movies/example_title.mkv",
        )
        .await;

        let ahmed = seed_person(&db.handle, "Ahmed Hassan").await;
        let t = now_secs();
        credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: ahmed.id.clone(),
                character_name: Some("Ali".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit ahmed");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=ahmed")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1, "item matched via cast name");
        assert_eq!(body["items"][0]["item"]["title"], "Example Title");
        let people = body["people"].as_array().unwrap();
        assert_eq!(people.len(), 1);
        assert_eq!(people[0]["name"], "Ahmed Hassan");
        assert_eq!(people[0]["credit_count"], 1);
    }

    #[tokio::test]
    async fn search_ignores_character_and_role_names() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        let item = seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(2022),
            "/movies/example_title.mkv",
        )
        .await;

        let t = now_secs();
        // Character name matches the query — the person's name does not.
        let actor = seed_person(&db.handle, "Bob Smith").await;
        credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: item.id.clone(),
                person_id: actor.id,
                character_name: Some("Ahmed".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit cast");

        // Crew job matches the query — again, the person's name does not.
        let director = seed_person(&db.handle, "Jane Doe").await;
        credit_as_crew(
            &db.handle,
            &NewMediaItemCrew {
                media_item_id: item.id,
                person_id: director.id,
                job: "Ahmed unit".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit crew");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=ahmed")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 0, "role/character names never match");
        assert!(body["people"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn search_caps_people_results_at_twenty() {
        let db = test_db().await;

        // A creditless name is not content the viewer can open, so every person
        // needs a visible credit.
        let lib = seed_movie_library(&db.handle).await;
        let item = seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Neutral Movie",
            Some(2020),
            "/movies/cap_people.mkv",
        )
        .await;
        for i in 0..25 {
            let person = seed_person(&db.handle, &format!("Ahmed {i}")).await;
            credit_as_cast(
                &db.handle,
                &NewMediaItemCast {
                    media_item_id: item.id.clone(),
                    person_id: person.id,
                    character_name: None,
                    billing_order: None,
                    created_at: now_secs(),
                },
            )
            .await
            .expect("credit");
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=ahmed")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["people"].as_array().unwrap().len(), 20);
        assert_eq!(body["total"], 1);
    }

    #[tokio::test]
    async fn search_orders_people_by_credit_count_then_name_and_caps_at_twenty() {
        let db = test_db().await;
        let t = now_secs();

        let lib = seed_movie_library(&db.handle).await;
        let mut items = Vec::new();
        for i in 0..4 {
            let item = seed_item_in_library(
                &db.handle,
                &db.pool,
                lib.id.clone(),
                &format!("Alpha Movie {i}"),
                Some(2020),
                &format!("/movies/alpha_{i}.mkv"),
            )
            .await;
            items.push(item);
        }

        // Three credits (2 cast + 1 crew) — must sort first.
        let top = seed_person(&db.handle, "Alpha Top").await;
        credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: items[0].id.clone(),
                person_id: top.id.clone(),
                character_name: None,
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("credit top cast 1");
        credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: items[1].id.clone(),
                person_id: top.id.clone(),
                character_name: None,
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("credit top cast 2");
        credit_as_crew(
            &db.handle,
            &NewMediaItemCrew {
                media_item_id: items[2].id.clone(),
                person_id: top.id.clone(),
                job: "Producer".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit top crew");

        // Two people tied at one credit each — the tie breaks by name ASC.
        let tie_one = seed_person(&db.handle, "Alpha Tie One").await;
        credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: items[3].id.clone(),
                person_id: tie_one.id.clone(),
                character_name: None,
                billing_order: None,
                created_at: t,
            },
        )
        .await
        .expect("credit tie one");
        let tie_two = seed_person(&db.handle, "Alpha Tie Two").await;
        credit_as_crew(
            &db.handle,
            &NewMediaItemCrew {
                media_item_id: items[3].id.clone(),
                person_id: tie_two.id.clone(),
                job: "Editor".to_owned(),
                created_at: t,
            },
        )
        .await
        .expect("credit tie two");

        // Fill past the 20-person cap with names sorting after the ties, so the
        // ordering stays assertable; a person with no visible credit is not a result.
        for i in 0..25 {
            let filler = seed_person(&db.handle, &format!("Alpha Zulu {i}")).await;
            credit_as_cast(
                &db.handle,
                &NewMediaItemCast {
                    media_item_id: items[3].id.clone(),
                    person_id: filler.id,
                    character_name: None,
                    billing_order: None,
                    created_at: t,
                },
            )
            .await
            .expect("credit filler");
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=alpha")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let people = body["people"].as_array().unwrap();
        assert_eq!(people.len(), 20, "people list is capped at 20");
        assert_eq!(people[0]["name"], "Alpha Top");
        assert_eq!(people[0]["credit_count"], 3);
        assert_eq!(people[1]["name"], "Alpha Tie One");
        assert_eq!(people[1]["credit_count"], 1);
        assert_eq!(people[2]["name"], "Alpha Tie Two");
        assert_eq!(people[2]["credit_count"], 1);
    }

    #[tokio::test]
    async fn search_collapses_episodes_into_their_show() {
        let db = test_db().await;
        let t = now_secs();

        let tv_lib =
            mariner_core::test_support::seed_library(&db.handle, "Search TV", LibraryType::Tv, "")
                .await;
        let show =
            mariner_core::test_support::seed_tv_show(&db.handle, &tv_lib.id, "Example Title", None)
                .await;
        let season = mariner_core::test_support::seed_tv_season(&db.handle, &show.id, 1).await;

        // Episode title does NOT contain the query — the match comes from cast.
        let ep = seed_media_item_with(
            &db.handle,
            &tv_lib.id,
            "/tv/example_title/s01e01.mkv",
            SeedMediaItemOptions {
                size: 1_000,
                season_id: Some(season.id),
                episode_number: Some(1),
                ..Default::default()
            },
        )
        .await;
        mariner_core::test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(ep.id.clone())
                .title("Pilot".to_owned())
                .year(Some(2024))
                .runtime(Some(45))
                .overview(None)
                .poster_url(None)
                .provider_id(None)
                .provider(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("seed episode metadata");

        let ahmed = seed_person(&db.handle, "Ahmed Hassan").await;
        credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: ep.id,
                person_id: ahmed.id,
                character_name: Some("Ali".to_owned()),
                billing_order: Some(1),
                created_at: t,
            },
        )
        .await
        .expect("credit ahmed");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=ahmed")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1, "the episode counts once, as its show");
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["kind"], "tv");
        assert_eq!(items[0]["show"]["title"], "Example Title");
        // The episode rolls up into the show's season subtree, with no flat
        // episode item.
        let seasons = items[0]["seasons"].as_array().unwrap();
        assert_eq!(seasons.len(), 1);
        let episodes = seasons[0]["episodes"].as_array().unwrap();
        assert_eq!(episodes.len(), 1);
        assert_eq!(episodes[0]["title"], "Pilot");
        assert_eq!(body["people"][0]["name"], "Ahmed Hassan");
    }

    #[tokio::test]
    async fn search_type_tv_returns_shows_not_episodes_or_movies() {
        let db = test_db().await;
        let t = now_secs();

        // A movie whose title matches the query — must NOT appear for type=tv.
        let movie_lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            movie_lib.id,
            "Example Title",
            Some(2020),
            "/movies/odyssey.mkv",
        )
        .await;

        let tv_lib =
            mariner_core::test_support::seed_library(&db.handle, "Search TV", LibraryType::Tv, "")
                .await;
        let show =
            mariner_core::test_support::seed_tv_show(&db.handle, &tv_lib.id, "Example Title", None)
                .await;
        let season = mariner_core::test_support::seed_tv_season(&db.handle, &show.id, 1).await;
        let ep = seed_media_item_with(
            &db.handle,
            &tv_lib.id,
            "/tv/series/s01e01.mkv",
            SeedMediaItemOptions {
                size: 1_000,
                season_id: Some(season.id),
                episode_number: Some(1),
                ..Default::default()
            },
        )
        .await;
        mariner_core::test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(ep.id)
                .title("Pilot".to_owned())
                .year(Some(2024))
                .runtime(Some(45))
                .overview(None)
                .poster_url(None)
                .provider_id(None)
                .provider(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("seed episode metadata");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=example&type=tv")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["kind"], "tv");
        assert_eq!(items[0]["show"]["title"], "Example Title");
        let seasons = items[0]["seasons"].as_array().unwrap();
        assert_eq!(seasons.len(), 1);
        assert_eq!(seasons[0]["episodes"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn search_paginates_combined_items_and_shows_in_title_order() {
        let db = test_db().await;

        // Two movies and two shows all matching "the": the union must slice the
        // combined title-ordered list, not each kind separately.
        let movie_lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            movie_lib.id.clone(),
            "The Delta Movie",
            Some(2000),
            "/movies/delta.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            movie_lib.id,
            "The Gamma Movie",
            Some(2001),
            "/movies/gamma.mkv",
        )
        .await;

        let tv_lib =
            mariner_core::test_support::seed_library(&db.handle, "Search TV", LibraryType::Tv, "")
                .await;
        mariner_core::test_support::seed_enriched_tv_show(
            &db.handle,
            &tv_lib.id,
            "The Alpha Show",
            None,
        )
        .await;
        mariner_core::test_support::seed_enriched_tv_show(
            &db.handle,
            &tv_lib.id,
            "The Beta Show",
            None,
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        // Page 1: both shows — their titles sort ahead of the movies'.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=the&limit=2")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 4, "union total counts items + shows");
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["kind"], "tv");
        assert_eq!(items[0]["show"]["title"], "The Alpha Show");
        let seasons = items[0]["seasons"].as_array().unwrap();
        assert_eq!(seasons.len(), 0, "seeded show has no episodes");
        assert_eq!(items[1]["kind"], "tv");
        assert_eq!(items[1]["show"]["title"], "The Beta Show");

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=the&limit=2&offset=2")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 4);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["kind"], "movie");
        assert_eq!(items[0]["item"]["title"], "The Delta Movie");
        assert!(items[0]["item"].get("episode_count").is_none());
        assert_eq!(items[1]["item"]["title"], "The Gamma Movie");
    }

    #[tokio::test]
    async fn search_hides_restricted_shows_from_restricted_kids() {
        let db = test_db().await;

        let tv_lib =
            mariner_core::test_support::seed_library(&db.handle, "Search TV", LibraryType::Tv, "")
                .await;
        mariner_core::test_support::seed_enriched_tv_show(
            &db.handle,
            &tv_lib.id,
            "Ahmed's R-rated Show",
            Some("R"),
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let admin_token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("admin session");

        let kid = state
            .user_service
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");
        state
            .user_service
            .update_user(kid.id.clone(), None, false, Some("PG-13"), None)
            .await
            .expect("set restriction");
        let kid_token = state
            .auth_service
            .create_session(kid.id)
            .await
            .expect("kid session");

        let app = router().with_state(state);

        // The title matches, but a PG-13 kid must not see an R-rated show: the
        // shows branch carries the same restriction and the union total reflects it.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=ahmed")
                    .header("cookie", format!("mariner_session={kid_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(
            body["total"], 0,
            "restricted show must not count in the union total"
        );
        assert_eq!(body["items"].as_array().unwrap().len(), 0);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=ahmed")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["show"]["title"], "Ahmed's R-rated Show");
    }

    /// Seed a credited person in a fresh library — the people-scope fixtures.
    async fn seed_credited_person(
        db: &mariner_core::test_support::TestDb,
        person_name: &str,
    ) -> LibraryId {
        let lib = seed_movie_library(&db.handle).await;
        let item = seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(1999),
            "/movies/matrix_people.mkv",
        )
        .await;
        let person = seed_person(&db.handle, person_name).await;
        credit_as_cast(
            &db.handle,
            &NewMediaItemCast {
                media_item_id: item.id,
                person_id: person.id,
                character_name: Some("Neo".to_owned()),
                billing_order: Some(1),
                created_at: now_secs(),
            },
        )
        .await
        .expect("credit");
        lib.id
    }

    #[tokio::test]
    async fn search_people_excludes_people_from_ungranted_libraries() {
        let db = test_db().await;
        seed_credited_person(&db, "Keanu Reeves").await;

        let (state, token) = standard_user_state(&db, &[], None).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=keanu")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 0);
        assert!(
            body["people"].as_array().unwrap().is_empty(),
            "a person with no credit in a granted library is not a result"
        );
    }

    #[tokio::test]
    async fn search_people_are_scoped_to_granted_libraries() {
        let db = test_db().await;
        let lib = seed_credited_person(&db, "Keanu Reeves").await;

        let (state, token) = standard_user_state(&db, &[lib], None).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=keanu")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let people = body["people"].as_array().unwrap();
        assert_eq!(people.len(), 1);
        assert_eq!(people[0]["name"], "Keanu Reeves");
        assert_eq!(people[0]["credit_count"], 1);
    }

    #[tokio::test]
    async fn search_suggests_a_correction_for_a_typo() {
        use crate::test_helpers::authenticated_test_state;

        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(2009),
            "/movies/example_title.mkv",
        )
        .await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=exmaple")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        // The typo matched nothing, so the service corrected it to Example Title.
        assert_eq!(body["suggestion"], "example");
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["item"]["title"], "Example Title");
    }

    #[tokio::test]
    async fn search_does_not_suggest_a_restricted_title() {
        let db = test_db().await;
        let lib = seed_movie_library(&db.handle).await;
        // A movie one edit away from the typo, but rated R.
        let item = seed_media_item_with(
            &db.handle,
            &lib.id,
            "/movies/example_title.mkv",
            SeedMediaItemOptions::default(),
        )
        .await;
        let t = now_secs();
        mariner_core::test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id)
                .title("Example Title".to_owned())
                .content_rating(Some("R".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("insert metadata");

        // A PG-13 viewer must not learn the R title from the fuzzy suggestion.
        let (state, token) = standard_user_state(&db, &[lib.id], Some("PG-13")).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/search?q=exmaple")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(
            body["suggestion"].is_null(),
            "a restricted title must never leak as a suggestion"
        );
        assert_eq!(body["total"], 0);
    }

    #[tokio::test]
    async fn search_rejects_an_over_long_query() {
        use crate::test_helpers::authenticated_test_state;

        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);
        let long = "a".repeat(300);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/search?q={long}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}
