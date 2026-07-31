//! Global search endpoint — matching against effective metadata titles.
//!
//! This is **local library search** — finding content already in Mariner's
//! own scanned/cached data. It is **not** a live query against external
//! metadata providers (TMDb/TVDb/MusicBrainz). See MAR-015.

use crate::error::ApiError;
use crate::routes::dto::{
    cast_summaries_from_batch, crew_summaries_from_batch, genre_summaries_from_batch, ItemResponse,
    PaginatedItemsParams, PaginatedItemsResponse,
};
use axum::extract::{Query, State};
use axum::Json;
use mariner_core::models::genre;
use mariner_core::models::media_item;
use mariner_core::models::metadata_override;
use serde::Deserialize;
use sqlx::SqlitePool;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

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

/// Default number of search results per page.
const DEFAULT_PAGE_LIMIT: i64 = 20;

/// Maximum number of search results per page.
const MAX_PAGE_LIMIT: i64 = 100;

fn clamp_pagination(params: &SearchParams) -> (i64, i64) {
    let offset = params.offset.unwrap_or(0).max(0);
    let limit = params
        .limit
        .unwrap_or(DEFAULT_PAGE_LIMIT)
        .clamp(1, MAX_PAGE_LIMIT);
    (offset, limit)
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
    State(db): State<SqlitePool>,
    Query(params): Query<SearchParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(&params);

    // Empty query returns empty results — not an error.
    if params.q.trim().is_empty() {
        return Ok(Json(PaginatedItemsResponse::from_items(
            PaginatedItemsParams {
                items: Vec::new(),
                total: 0,
                offset,
                limit,
            },
        )));
    }

    let media_type = params.r#type.as_deref();

    // Run count and results queries in parallel.
    let count_params = media_item::CountSearchByTitle {
        query: &params.q,
        media_type,
    };
    let search_params = media_item::SearchByTitle {
        query: &params.q,
        media_type,
        offset,
        limit,
    };
    let (total, items) = tokio::try_join!(
        media_item::count_search_by_title(&db, &count_params),
        media_item::search_by_title(&db, &search_params),
    )?;

    // Fetch effective metadata, genres, cast, and crew in parallel batch round-trips.
    let item_ids: Vec<i64> = items.iter().map(|i| i.id).collect();
    let (metadata_map, genre_map, cast_map, crew_map) = tokio::try_join!(
        metadata_override::effective_metadata_batch(&db, &item_ids),
        genre::find_genres_for_items_batch(&db, &item_ids),
        mariner_core::models::person::find_cast_for_items_batch(&db, &item_ids),
        mariner_core::models::person::find_crew_for_items_batch(&db, &item_ids),
    )?;

    let mut item_responses = Vec::with_capacity(items.len());
    for item in items {
        let meta = metadata_map.get(&item.id);
        let genres = genre_summaries_from_batch(&genre_map, item.id);
        let cast = cast_summaries_from_batch(&cast_map, item.id);
        let crew = crew_summaries_from_batch(&crew_map, item.id);
        item_responses.push(
            ItemResponse::from_item(&item, meta)
                .with_genres(genres)
                .with_cast(cast)
                .with_crew(crew),
        );
    }

    Ok(Json(PaginatedItemsResponse::from_items(
        PaginatedItemsParams {
            items: item_responses,
            total,
            offset,
            limit,
        },
    )))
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
    use mariner_core::models::library::{insert as insert_library, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::{self, NewMediaMetadata};
    use mariner_core::test_support::{now_secs, test_pool};
    use tower::util::ServiceExt;

    fn test_router(pool: SqlitePool) -> Router {
        Router::new()
            .route("/search", get(global_search))
            .with_state(pool)
    }

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Seed a media item with metadata in the given library for testing.
    async fn seed_item_in_library(
        pool: &SqlitePool,
        lib_id: i64,
        title: &str,
        year: Option<i64>,
        path: &str,
    ) -> mariner_core::models::MediaItem {
        let t = now_secs();

        let item = media_item::insert(
            pool,
            &NewMediaItem {
                library_id: lib_id,
                path: path.to_owned(),
                size: 1_000_000_000,
                mtime: t,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed item");

        media_metadata::insert(
            pool,
            &NewMediaMetadata {
                media_item_id: item.id,
                title: title.to_owned(),
                year,
                runtime: Some(120),
                overview: None,
                poster_url: None,
                provider_id: None,
                provider: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed metadata");

        item
    }

    /// Create a movie library for testing.
    async fn seed_movie_library(pool: &SqlitePool) -> mariner_core::models::library::Library {
        let t = now_secs();
        insert_library(
            pool,
            &NewLibrary {
                name: format!("Movies {}", t),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library")
    }

    #[tokio::test]
    async fn search_finds_matching_items_by_substring() {
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        let lib = seed_movie_library(&pool).await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(2014),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(2008),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(&pool, lib.id, "Example Title", Some(2020), "/movies/example_title.mkv").await;

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=incept")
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
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        let lib = seed_movie_library(&pool).await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=zzzzznotfound")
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
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        let lib = seed_movie_library(&pool).await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=")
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
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        // Movie
        let movie_lib = seed_movie_library(&pool).await;
        seed_item_in_library(
            &pool,
            movie_lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        // Show (TV library)
        let t = now_secs();
        let tv_lib = insert_library(
            &pool,
            &NewLibrary {
                name: "TV Shows".to_owned(),
                r#type: LibraryType::Tv,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed tv library");

        let tv_item = media_item::insert(
            &pool,
            &NewMediaItem {
                library_id: tv_lib.id,
                path: "/tv/example_title_ep1.mkv".to_owned(),
                size: 500_000_000,
                mtime: t,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed tv item");

        media_metadata::insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: tv_item.id,
                title: "Example Title: The Series - Pilot".to_owned(),
                year: Some(2024),
                runtime: Some(45),
                overview: None,
                poster_url: None,
                provider_id: None,
                provider: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed tv metadata");

        // Search with movie filter
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=example_title&type=movie")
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
        let app = test_router(pool.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=example_title")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 2, "no type filter finds all matches");

        // Search with tv filter
        let app = test_router(pool.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=example_title&type=tv")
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
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        let lib = seed_movie_library(&pool).await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        // Search with a type that has no matching items
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=example_title&type=music")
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
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        // Seed 3 movies all matching "The"
        let lib = seed_movie_library(&pool).await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(1999),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(2008),
            "/movies/example_title.mkv",
        )
        .await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(1972),
            "/movies/example_title.mkv",
        )
        .await;

        // First page: limit=2
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=the&limit=2")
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
        let app = test_router(pool.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=the&limit=2&offset=2")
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
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        let lib = seed_movie_library(&pool).await;
        seed_item_in_library(
            &pool,
            lib.id,
            "Example Title",
            Some(2010),
            "/movies/example_title.mkv",
        )
        .await;

        // SQLite LIKE is case-insensitive for ASCII by default
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=INCEPT")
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
        let pool = test_pool().await;
        let app = test_router(pool.clone());

        let lib = seed_movie_library(&pool).await;
        let t = now_secs();

        let item = media_item::insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/movies/example_title.mkv".to_owned(),
                size: 2_000_000_000,
                mtime: t,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed item");

        media_metadata::insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: item.id,
                title: "Example Title".to_owned(),
                year: Some(2010),
                runtime: Some(148),
                overview: Some("A thief who steals corporate secrets...".to_owned()),
                poster_url: None,
                provider_id: Some("tmdb-27205".to_owned()),
                provider: Some("tmdb".to_owned()),
                release_date: Some("2010-07-16".to_owned()),
                vote_average: Some(8.369),
                vote_count: Some(35678),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed metadata");

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/search?q=example_title")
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
        assert_eq!(result["id"], item.id);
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
