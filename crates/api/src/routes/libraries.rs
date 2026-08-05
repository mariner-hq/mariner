//! Library browsing endpoints — list, detail, and paginated items.
//!
//! Every response uses DTOs distinct from internal domain structs so that
//! future schema changes don't become API-breaking changes.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{LibraryResponse, PaginatedItemsResponse};
use crate::routes::pagination::clamp_pagination;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::LibraryId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{BrowseService, LibraryService};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

// Re-exported for modules that imported pagination from here before the
// shared `pagination` module existed (e.g. smart_playlists). New consumers
// should import from `super::pagination` directly.
pub use crate::routes::pagination::PaginationParams;

/// Routes for the libraries resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/libraries", get(list_libraries))
        .route("/api/v1/libraries/:id", get(get_library))
        .route("/api/v1/libraries/:id/items", get(get_library_items))
}

// ---------------------------------------------------------------------------
// Endpoints
// ---------------------------------------------------------------------------

/// List all configured libraries.
///
/// Returns every library ordered by name, each with the count of media items
/// it contains.
#[utoipa::path(
    get,
    path = "/api/v1/libraries",
    responses(
        (status = 200, description = "List of libraries", body = Vec<LibraryResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "libraries"
)]
pub async fn list_libraries(
    State(service): State<LibraryService>,
    _auth: AuthUser,
) -> Result<Json<Vec<LibraryResponse>>, ApiError> {
    let libraries = service.list_all().await?;

    let result = libraries
        .iter()
        .map(|l| LibraryResponse::from_library(&l.library, l.item_count))
        .collect();

    Ok(Json(result))
}

/// Get a single library by its id.
///
/// Returns detailed information including the count of media items.
#[utoipa::path(
    get,
    path = "/api/v1/libraries/{id}",
    responses(
        (status = 200, description = "Library details", body = LibraryResponse),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "libraries"
)]
pub async fn get_library(
    State(service): State<LibraryService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<LibraryResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let lib = service
        .get_by_id(LibraryId::parse_str(&id)?, restriction.as_ref())
        .await?;

    Ok(Json(LibraryResponse::from_library(
        &lib.library,
        lib.item_count,
    )))
}

/// Get paginated media items in a library.
///
/// Each item includes effective metadata (provider values with any manual
/// overrides layered on top).  Items are ordered by path.
#[utoipa::path(
    get,
    path = "/api/v1/libraries/{id}/items",
    params(
        ("id" = String, Path, description = "Library id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated items with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "libraries"
)]
pub async fn get_library_items(
    State(service): State<BrowseService>,
    auth: AuthUser,
    Path(library_id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let result = service
        .list_library_items(
            LibraryId::parse_str(&library_id)?,
            offset,
            limit,
            restriction.as_ref(),
        )
        .await?;

    Ok(Json(PaginatedItemsResponse::from_result(result)))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::pagination::{DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::domain::ItemId;
    use mariner_core::models::library::{insert, Library, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::{self, NewMediaMetadata};
    use mariner_core::test_support::{now_secs, test_pool};
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn seed_library(pool: &SqlitePool, name: &str, type_: LibraryType) -> Library {
        let t = now_secs();
        insert(
            pool,
            &NewLibrary {
                name: name.to_owned(),
                r#type: type_,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library")
    }

    async fn seed_item(
        pool: &SqlitePool,
        library_id: LibraryId,
        path: &str,
        size: i64,
    ) -> mariner_core::models::MediaItem {
        let t = now_secs();
        media_item::insert(
            pool,
            &NewMediaItem::builder()
                .library_id(library_id)
                .path(path.to_owned())
                .size(size)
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
        .expect("seed item")
    }

    async fn seed_metadata(
        pool: &SqlitePool,
        media_item_id: ItemId,
        title: &str,
        year: Option<i64>,
    ) {
        let t = now_secs();
        media_metadata::insert(
            pool,
            &NewMediaMetadata::builder()
                .media_item_id(media_item_id)
                .title(title.to_owned())
                .year(year)
                .runtime(Some(120))
                .overview(Some("Test overview".to_owned()))
                .poster_url(Some("http://example.com/poster.jpg".to_owned()))
                .provider_id(Some("test-1".to_owned()))
                .provider(Some("test".to_owned()))
                .release_date(Some("2023-01-01".to_owned()))
                .vote_average(Some(7.5))
                .vote_count(Some(100))
                .content_rating(Some("R".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");
    }

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn list_libraries_returns_all_libraries() {
        let pool = test_pool().await;

        seed_library(&pool, "Movies", LibraryType::Movie).await;
        seed_library(&pool, "TV Shows", LibraryType::Tv).await;

        let state = crate::AppState::new(pool, None);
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
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let libs = body.as_array().unwrap();
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[0]["name"], "Movies");
        assert_eq!(libs[0]["type"], "movie");
        assert_eq!(libs[1]["name"], "TV Shows");
        assert_eq!(libs[1]["type"], "tv");
    }

    #[tokio::test]
    async fn list_libraries_returns_empty_array_when_none() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body.as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn get_library_returns_library_by_id() {
        let pool = test_pool().await;

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

        let state = crate::AppState::new(pool, None);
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
                    .uri(format!("/api/v1/libraries/{}", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["id"], lib.id.to_string());
        assert_eq!(body["name"], "Movies");
        assert_eq!(body["type"], "movie");
        assert_eq!(body["item_count"], 0);
    }

    #[tokio::test]
    async fn get_library_returns_404_for_nonexistent_id() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
        assert!(body["message"]
            .as_str()
            .unwrap()
            .contains("00000000-0000-4000-8000-000000000000"));
    }

    #[tokio::test]
    async fn library_items_returns_paginated_items_with_metadata() {
        let pool = test_pool().await;

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

        // Insert 3 items with metadata.
        for i in 0..3 {
            let item = seed_item(
                &pool,
                lib.id.clone(),
                &format!("/movies/movie_{}.mkv", i),
                1_000_000 * (i + 1),
            )
            .await;
            seed_metadata(&pool, item.id, &format!("Movie {}", i), Some(2020 + i)).await;
        }

        let state = crate::AppState::new(pool, None);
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
                    .uri(format!(
                        "/api/v1/libraries/{}/items?offset=0&limit=2",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 3);
        assert_eq!(body["offset"], 0);
        assert_eq!(body["limit"], 2);
        assert_eq!(body["items"].as_array().unwrap().len(), 2);

        // Each item should have effective metadata merged in.
        for item in body["items"].as_array().unwrap() {
            assert!(
                item["title"].as_str().is_some(),
                "item should have a title from merged metadata"
            );
            assert!(item["genres"].is_array(), "item should have a genres array");
        }
    }

    #[tokio::test]
    async fn library_items_paginates_past_boundary() {
        let pool = test_pool().await;

        let lib = seed_library(&pool, "Music", LibraryType::Music).await;

        // Insert 5 items.
        for i in 0..5 {
            let item = seed_item(
                &pool,
                lib.id.clone(),
                &format!("/music/track_{}.flac", i),
                10_000_000,
            )
            .await;
            seed_metadata(&pool, item.id, &format!("Track {}", i), Some(2020)).await;
        }

        let state = crate::AppState::new(pool, None);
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

        // Get page 2 (offset=3, limit=2).
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/libraries/{}/items?offset=3&limit=2",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        // Total is still 5, but only 2 items returned (items 3 and 4).
        assert_eq!(body["total"], 5);
        assert_eq!(body["items"].as_array().unwrap().len(), 2);
        // We only requested offset=3, limit=2, so items at indexes 3 and 4.
        assert_eq!(body["items"][0]["title"], "Track 3");
        assert_eq!(body["items"][1]["title"], "Track 4");
    }

    #[tokio::test]
    async fn library_items_offset_exceeds_total_returns_empty_items() {
        let pool = test_pool().await;

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
        seed_item(&pool, lib.id.clone(), "/movies/one.mkv", 1_000_000).await;

        let state = crate::AppState::new(pool, None);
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

        // offset=100 for a library with 1 item.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/libraries/{}/items?offset=100&limit=10",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn library_items_returns_404_for_nonexistent_library() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries/00000000-0000-4000-8000-000000000000/items")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn library_items_default_pagination_is_sane() {
        let pool = test_pool().await;

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

        // Insert 25 items (default limit is 20).
        for i in 0..25 {
            let item = seed_item(
                &pool,
                lib.id.clone(),
                &format!("/movies/movie_{}.mkv", i),
                1_000_000,
            )
            .await;
            seed_metadata(&pool, item.id, &format!("Movie {}", i), Some(2020)).await;
        }

        let state = crate::AppState::new(pool, None);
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

        // No pagination params — use defaults.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/items", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 25);
        assert_eq!(body["limit"], 20);
        assert_eq!(body["items"].as_array().unwrap().len(), 20);
    }

    #[tokio::test]
    async fn item_response_includes_effective_metadata() {
        let pool = test_pool().await;

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
        let item = seed_item(&pool, lib.id.clone(), "/movies/test.mkv", 1_000_000).await;
        seed_metadata(&pool, item.id, "Example Title", Some(2010)).await;

        let state = crate::AppState::new(pool, None);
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
                    .uri(format!(
                        "/api/v1/libraries/{}/items?offset=0&limit=10",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let item = &body["items"][0];
        assert_eq!(item["title"], "Example Title");
        assert_eq!(item["year"], 2010);
        assert_eq!(item["runtime"], 120);
        assert_eq!(item["overview"], "Test overview");
        assert_eq!(item["poster_url"], "http://example.com/poster.jpg");
        assert_eq!(item["provider"], "test");
        assert_eq!(item["release_date"], "2023-01-01");
        assert!((item["vote_average"].as_f64().unwrap() - 7.5).abs() < 0.001);
        assert_eq!(item["vote_count"], 100);
        assert_eq!(item["content_rating"], "R");
        assert!(item["genres"].is_array());
    }

    #[tokio::test]
    async fn item_response_without_metadata_has_null_title() {
        let pool = test_pool().await;

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
        seed_item(&pool, lib.id.clone(), "/movies/no_meta.mkv", 1_000_000).await;

        let state = crate::AppState::new(pool, None);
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
                    .uri(format!("/api/v1/libraries/{}/items", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let item = &body["items"][0];
        assert!(
            item["title"].is_null(),
            "title should be null when no metadata"
        );
        assert!(item["content_rating"].is_null());
        assert!(!item["has_overrides"].as_bool().unwrap());
    }

    #[tokio::test]
    async fn clamp_pagination_enforces_upper_bound() {
        let params = PaginationParams {
            offset: Some(0),
            limit: Some(200),
        };
        let (_offset, limit) = clamp_pagination(params);
        assert_eq!(limit, MAX_PAGE_LIMIT);
    }

    #[tokio::test]
    async fn clamp_pagination_enforces_lower_bound() {
        let params = PaginationParams {
            offset: Some(0),
            limit: Some(0),
        };
        let (_offset, limit) = clamp_pagination(params);
        assert_eq!(limit, 1);
    }

    #[tokio::test]
    async fn clamp_pagination_uses_defaults() {
        let params = PaginationParams {
            offset: None,
            limit: None,
        };
        let (offset, limit) = clamp_pagination(params);
        assert_eq!(offset, 0);
        assert_eq!(limit, DEFAULT_PAGE_LIMIT);
    }
}
