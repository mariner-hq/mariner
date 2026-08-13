//! Global search endpoint — matching against effective metadata titles.
//!
//! This is **local library search** — finding content already in Mariner's
//! own scanned/cached data. It is **not** a live query against external
//! metadata providers (TMDb/TVDb/MusicBrainz). See MAR-015.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::PaginatedItemsResponse;
use crate::routes::pagination::{clamp_pagination, PaginationParams};
use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::SearchService;
use serde::Deserialize;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the search resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/search", get(global_search))
}

/// Query parameters for the search endpoint.
#[derive(Debug, Deserialize)]
pub struct SearchParams {
    /// The search query — matched as a substring against effective metadata titles.
    pub q: String,
    /// Optional media type filter (e.g. "movie", "tv", "music").
    /// When omitted, all types are searched.
    pub r#type: Option<String>,
    /// Number of items to skip (default: 0).
    pub offset: Option<i64>,
    /// Maximum items to return (default: 20, max: 100).
    pub limit: Option<i64>,
}

/// Search media items by title substring.
///
/// Searches across all libraries, matching against effective metadata titles
/// (not raw filenames). Optionally filtered by media type.
///
/// Returns paginated results ordered by title. An empty search query returns
/// an empty result list — it is not an error.
#[utoipa::path(
    get,
    path = "/api/v1/search",
    params(
        ("q" = String, Query, description = "Search query — substring match against effective metadata title"),
        ("type" = Option<String>, Query, description = "Optional media type filter (e.g. 'movie', 'tv', 'music')"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated search results with effective metadata", body = PaginatedItemsResponse),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "search"
)]
pub async fn global_search(
    State(service): State<SearchService>,
    auth: AuthUser,
    Query(params): Query<SearchParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(PaginationParams {
        offset: params.offset,
        limit: params.limit,
    });
    let media_type = params.r#type.as_deref();
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );

    let result = service
        .search(&params.q, media_type, offset, limit, restriction.as_ref())
        .await?;
    Ok(Json(PaginatedItemsResponse::from_result(result)))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::domain::LibraryId;
    use mariner_core::models::library::LibraryType;
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::NewMediaMetadata;
    use mariner_core::test_support::{now_secs, test_db};
    use mariner_core::write_actor::WriteActorHandle;
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Seed a media item with metadata in the given library for testing.
    async fn seed_item_in_library(
        handle: &WriteActorHandle,
        _pool: &SqlitePool,
        lib_id: LibraryId,
        title: &str,
        year: Option<i64>,
        path: &str,
    ) -> mariner_core::models::MediaItem {
        let t = now_secs();

        let item = media_item::insert(
            handle,
            &NewMediaItem::builder()
                .library_id(lib_id)
                .path(path.to_owned())
                .size(1_000_000_000)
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
        .expect("seed item");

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
    async fn seed_movie_library(
        handle: &WriteActorHandle,
    ) -> mariner_core::models::library::Library {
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
    async fn search_finds_matching_items_by_substring() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(2014),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(2008),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(2020),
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
                    .uri("/api/v1/search?q=incept")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["title"], "Example Title");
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

        // Movie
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

        // Show (TV library)
        let t = now_secs();
        let tv_lib =
            mariner_core::test_support::seed_library(&db.handle, "TV Shows", LibraryType::Tv, "")
                .await;

        let tv_item = media_item::insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(tv_lib.id)
                .path("/tv/example_title_ep1.mkv".to_owned())
                .size(500_000_000)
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
        .expect("seed tv item");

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

        // Search with movie filter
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
        assert_eq!(body["items"][0]["title"], "Example Title");

        // Search without type filter returns both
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

        // Search with tv filter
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
        assert_eq!(body["items"][0]["title"], "Example Title: The Series - Pilot");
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

        // Search with a type that has no matching items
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

        // Seed 3 movies all matching "The"
        let lib = seed_movie_library(&db.handle).await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(1999),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id.clone(),
            "Example Title",
            Some(2008),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(
            &db.handle,
            &db.pool,
            lib.id,
            "Example Title",
            Some(1972),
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

        // First page: limit=2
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
        assert_eq!(body["total"], 3);
        assert_eq!(body["items"].as_array().unwrap().len(), 2);
        assert_eq!(body["offset"], 0);
        assert_eq!(body["limit"], 2);

        // Second page: offset=2, limit=2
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
                    .uri("/api/v1/search?q=INCEPT")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["title"], "Example Title");
    }

    #[tokio::test]
    async fn search_returns_effective_metadata_with_items() {
        let db = test_db().await;

        let lib = seed_movie_library(&db.handle).await;
        let t = now_secs();

        let item = media_item::insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path("/movies/example_title.mkv".to_owned())
                .size(2_000_000_000)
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
        .expect("seed item");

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
        let result = &body["items"][0];

        // Item fields
        assert_eq!(result["id"], item.id.to_string());
        assert_eq!(result["path"], "/movies/example_title.mkv");
        assert_eq!(result["size"], 2_000_000_000);

        // Metadata fields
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
}
