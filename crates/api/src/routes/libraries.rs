//! Library browsing endpoints — list, detail, and paginated items.
//!
//! Every response uses DTOs distinct from internal domain structs so that
//! future schema changes don't become API-breaking changes.

use crate::error::ApiError;
use crate::routes::dto::{ItemResponse, LibraryResponse, PaginatedItemsResponse};
use axum::extract::{Path, Query, State};
use axum::Json;
use mariner_core::models::library::{self};
use mariner_core::models::media_item;
use mariner_core::models::metadata_override::{self, effective_metadata};
use sqlx::SqlitePool;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Query parameters for paginated item listing.
#[derive(Debug, serde::Deserialize)]
pub struct PaginationParams {
    /// Number of items to skip (default: 0).
    pub offset: Option<i64>,
    /// Maximum items to return (default: 20, max: 100).
    pub limit: Option<i64>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Default number of items per page.
const DEFAULT_PAGE_LIMIT: i64 = 20;

/// Maximum number of items per page.
const MAX_PAGE_LIMIT: i64 = 100;

fn clamp_pagination(params: PaginationParams) -> (i64, i64) {
    let offset = params.offset.unwrap_or(0).max(0);
    let limit = params
        .limit
        .unwrap_or(DEFAULT_PAGE_LIMIT)
        .clamp(1, MAX_PAGE_LIMIT);
    (offset, limit)
}

/// Build an `ItemResponse` for a media item by fetching its effective metadata.
pub(crate) async fn item_with_metadata(
    pool: &SqlitePool,
    item: mariner_core::models::MediaItem,
) -> Result<ItemResponse, ApiError> {
    let meta = effective_metadata(pool, item.id).await?;

    Ok(ItemResponse {
        id: item.id,
        library_id: item.library_id,
        path: item.path,
        size: item.size,
        mtime: item.mtime,
        missing_since: item.missing_since,
        created_at: item.created_at,
        updated_at: item.updated_at,
        title: meta.as_ref().map(|m| m.title.clone()),
        year: meta.as_ref().and_then(|m| m.year),
        runtime: meta.as_ref().and_then(|m| m.runtime),
        overview: meta.as_ref().and_then(|m| m.overview.clone()),
        poster_url: meta.as_ref().and_then(|m| m.poster_url.clone()),
        provider_id: meta.as_ref().and_then(|m| m.provider_id.clone()),
        provider: meta.as_ref().and_then(|m| m.provider.clone()),
        release_date: meta.as_ref().and_then(|m| m.release_date.clone()),
        vote_average: meta.as_ref().and_then(|m| m.vote_average),
        vote_count: meta.as_ref().and_then(|m| m.vote_count),
        has_overrides: meta.map(|m| m.has_overrides).unwrap_or(false),
    })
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
    State(db): State<SqlitePool>,
) -> Result<Json<Vec<LibraryResponse>>, ApiError> {
    let libraries = library::find_all(&db).await?;

    let ids: Vec<i64> = libraries.iter().map(|l| l.id).collect();
    let counts = media_item::counts_by_library_ids(&db, &ids).await?;

    let result = libraries
        .into_iter()
        .map(|lib| {
            let item_count = counts.get(&lib.id).copied().unwrap_or(0);
            LibraryResponse {
                id: lib.id,
                name: lib.name,
                r#type: lib.r#type.as_str().to_owned(),
                item_count,
                created_at: lib.created_at,
                updated_at: lib.updated_at,
            }
        })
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
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "libraries"
)]
pub async fn get_library(
    State(db): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<LibraryResponse>, ApiError> {
    let lib = library::find_by_id(&db, id).await?;
    let item_count = media_item::count_by_library_id(&db, lib.id).await?;

    Ok(Json(LibraryResponse {
        id: lib.id,
        name: lib.name,
        r#type: lib.r#type.as_str().to_owned(),
        item_count,
        created_at: lib.created_at,
        updated_at: lib.updated_at,
    }))
}

/// Get paginated media items in a library.
///
/// Each item includes effective metadata (provider values with any manual
/// overrides layered on top).  Items are ordered by path.
#[utoipa::path(
    get,
    path = "/api/v1/libraries/{id}/items",
    params(
        ("id" = i64, Path, description = "Library id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated items with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "libraries"
)]
pub async fn get_library_items(
    State(db): State<SqlitePool>,
    Path(library_id): Path<i64>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    // Verify the library exists first (so we return 404 for a bad id, not an empty list).
    let _lib = library::find_by_id(&db, library_id).await?;

    let (offset, limit) = clamp_pagination(params);
    let total = media_item::count_by_library_id(&db, library_id).await?;
    let items = media_item::find_by_library_id_paginated(&db, library_id, offset, limit).await?;

    // Fetch effective metadata for all items in a single batch round-trip
    // (2 queries) instead of N+1 per-item queries.
    let item_ids: Vec<i64> = items.iter().map(|i| i.id).collect();
    let metadata_map = metadata_override::effective_metadata_batch(&db, &item_ids).await?;

    let mut item_responses = Vec::with_capacity(items.len());
    for item in items {
        let meta = metadata_map.get(&item.id);
        item_responses.push(ItemResponse {
            id: item.id,
            library_id: item.library_id,
            path: item.path,
            size: item.size,
            mtime: item.mtime,
            missing_since: item.missing_since,
            created_at: item.created_at,
            updated_at: item.updated_at,
            title: meta.map(|m| m.title.clone()),
            year: meta.and_then(|m| m.year),
            runtime: meta.and_then(|m| m.runtime),
            overview: meta.and_then(|m| m.overview.clone()),
            poster_url: meta.and_then(|m| m.poster_url.clone()),
            provider_id: meta.and_then(|m| m.provider_id.clone()),
            provider: meta.and_then(|m| m.provider.clone()),
            release_date: meta.and_then(|m| m.release_date.clone()),
            vote_average: meta.and_then(|m| m.vote_average),
            vote_count: meta.and_then(|m| m.vote_count),
            has_overrides: meta.map(|m| m.has_overrides).unwrap_or(false),
        });
    }

    Ok(Json(PaginatedItemsResponse {
        items: item_responses,
        total,
        offset,
        limit,
    }))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use mariner_core::models::library::{insert, Library, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::{self, NewMediaMetadata};
    use mariner_core::test_support::{now_secs, test_pool};
    use tower::util::ServiceExt;

    fn test_router(pool: SqlitePool) -> Router {
        Router::new()
            .route("/libraries", get(list_libraries))
            .route("/libraries/:id", get(get_library))
            .route("/libraries/:id/items", get(get_library_items))
            .with_state(pool)
    }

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
        library_id: i64,
        path: &str,
        size: i64,
    ) -> mariner_core::models::MediaItem {
        let t = now_secs();
        media_item::insert(
            pool,
            &NewMediaItem {
                library_id,
                path: path.to_owned(),
                size,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed item")
    }

    async fn seed_metadata(pool: &SqlitePool, media_item_id: i64, title: &str, year: Option<i64>) {
        let t = now_secs();
        media_metadata::insert(
            pool,
            &NewMediaMetadata {
                media_item_id,
                title: title.to_owned(),
                year,
                runtime: Some(120),
                overview: Some("Test overview".to_owned()),
                poster_url: Some("http://example.com/poster.jpg".to_owned()),
                provider_id: Some("test-1".to_owned()),
                provider: Some("test".to_owned()),
                release_date: Some("2023-01-01".to_owned()),
                vote_average: Some(7.5),
                vote_count: Some(100),
                created_at: t,
                updated_at: t,
            },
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
        let app = test_router(pool.clone());

        seed_library(&pool, "Movies", LibraryType::Movie).await;
        seed_library(&pool, "TV Shows", LibraryType::Tv).await;

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/libraries")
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
        let pool = test_pool().await;
        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/libraries")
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
        let app = test_router(pool.clone());

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/libraries/{}", lib.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["id"], lib.id);
        assert_eq!(body["name"], "Movies");
        assert_eq!(body["type"], "movie");
        assert_eq!(body["item_count"], 0);
    }

    #[tokio::test]
    async fn get_library_returns_404_for_nonexistent_id() {
        let pool = test_pool().await;
        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/libraries/9999")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
        assert!(body["message"].as_str().unwrap().contains("9999"));
    }

    #[tokio::test]
    async fn library_items_returns_paginated_items_with_metadata() {
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

        // Insert 3 items with metadata.
        for i in 0..3 {
            let item = seed_item(
                &pool,
                lib.id,
                &format!("/movies/movie_{}.mkv", i),
                1_000_000 * (i + 1),
            )
            .await;
            seed_metadata(&pool, item.id, &format!("Movie {}", i), Some(2020 + i)).await;
        }

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/libraries/{}/items?offset=0&limit=2", lib.id))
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
        }
    }

    #[tokio::test]
    async fn library_items_paginates_past_boundary() {
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        let lib = seed_library(&pool, "Music", LibraryType::Music).await;

        // Insert 5 items.
        for i in 0..5 {
            let item = seed_item(
                &pool,
                lib.id,
                &format!("/music/track_{}.flac", i),
                10_000_000,
            )
            .await;
            seed_metadata(&pool, item.id, &format!("Track {}", i), Some(2020)).await;
        }

        // Get page 2 (offset=3, limit=2).
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/libraries/{}/items?offset=3&limit=2", lib.id))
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
        let app = test_router(pool.clone());

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
        seed_item(&pool, lib.id, "/movies/one.mkv", 1_000_000).await;

        // offset=100 for a library with 1 item.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/libraries/{}/items?offset=100&limit=10", lib.id))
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
        let pool = test_pool().await;
        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/libraries/9999/items")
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
        let app = test_router(pool.clone());

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;

        // Insert 25 items (default limit is 20).
        for i in 0..25 {
            let item = seed_item(
                &pool,
                lib.id,
                &format!("/movies/movie_{}.mkv", i),
                1_000_000,
            )
            .await;
            seed_metadata(&pool, item.id, &format!("Movie {}", i), Some(2020)).await;
        }

        // No pagination params — use defaults.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/libraries/{}/items", lib.id))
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
        let app = test_router(pool.clone());

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
        let item = seed_item(&pool, lib.id, "/movies/test.mkv", 1_000_000).await;
        seed_metadata(&pool, item.id, "Example Title", Some(2010)).await;

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/libraries/{}/items?offset=0&limit=10", lib.id))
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
    }

    #[tokio::test]
    async fn item_response_without_metadata_has_null_title() {
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        let lib = seed_library(&pool, "Movies", LibraryType::Movie).await;
        seed_item(&pool, lib.id, "/movies/no_meta.mkv", 1_000_000).await;

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/libraries/{}/items", lib.id))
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
