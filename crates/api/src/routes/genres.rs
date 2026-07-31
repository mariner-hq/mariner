//! Genre browsing endpoints — list, detail, and paginated items.
//!
//! Every response uses DTOs distinct from internal domain structs so that
//! future schema changes don't become API-breaking changes.

use crate::error::ApiError;
use crate::routes::dto::{
    cast_summaries_from_batch, crew_summaries_from_batch, genre_summaries_from_batch,
    GenreResponse, ItemResponse, PaginatedItemsParams, PaginatedItemsResponse,
};
use axum::extract::{Path, Query, State};
use axum::Json;
use mariner_core::domain::{GenreId, ItemId};
use mariner_core::models::genre;
use mariner_core::models::media_item;
use mariner_core::models::metadata_override;
use sqlx::SqlitePool;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

// Reuse PaginationParams from libraries — shared query params for offset/limit.
use super::libraries::clamp_pagination;
use super::libraries::PaginationParams;

// ---------------------------------------------------------------------------
// Endpoints
// ---------------------------------------------------------------------------

/// List all genres.
///
/// Returns every genre ordered by name, each with the count of tagged media
/// items it contains.
#[utoipa::path(
    get,
    path = "/api/v1/genres",
    responses(
        (status = 200, description = "List of genres", body = Vec<GenreResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "genres"
)]
pub async fn list_genres(
    State(db): State<SqlitePool>,
) -> Result<Json<Vec<GenreResponse>>, ApiError> {
    let genres = genre::find_all(&db).await?;

    let ids: Vec<GenreId> = genres.iter().map(|g| g.id).collect();
    let counts = genre::count_items_by_genres_batch(&db, &ids).await?;

    let result = genres
        .into_iter()
        .map(|g| {
            let item_count = counts.get(&g.id).copied().unwrap_or(0);
            GenreResponse::from_genre(&g, item_count)
        })
        .collect();

    Ok(Json(result))
}

/// Get a single genre by its id.
///
/// Returns detailed information including the count of tagged media items.
#[utoipa::path(
    get,
    path = "/api/v1/genres/{id}",
    responses(
        (status = 200, description = "Genre details", body = GenreResponse),
        (status = 404, description = "Genre not found", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "genres"
)]
pub async fn get_genre(
    State(db): State<SqlitePool>,
    Path(id): Path<i64>,
) -> Result<Json<GenreResponse>, ApiError> {
    let genre = genre::find_by_id(&db, GenreId(id)).await?;
    let item_count = genre::count_items_by_genre(&db, genre.id).await?;

    Ok(Json(GenreResponse::from_genre(&genre, item_count)))
}

/// Get paginated media items tagged with a genre.
///
/// Each item includes effective metadata (provider values with any manual
/// overrides layered on top). Items are ordered by path.
#[utoipa::path(
    get,
    path = "/api/v1/genres/{id}/items",
    params(
        ("id" = i64, Path, description = "Genre id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated items with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Genre not found", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "genres"
)]
pub async fn get_genre_items(
    State(db): State<SqlitePool>,
    Path(genre_id): Path<i64>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    // Verify the genre exists first (so we return 404 for a bad id, not an empty list).
    let _genre = genre::find_by_id(&db, GenreId(genre_id)).await?;

    let (offset, limit) = clamp_pagination(params);
    let total = genre::count_items_by_genre(&db, GenreId(genre_id)).await?;
    let items = media_item::find_by_genre_id_paginated(
        &db,
        &media_item::FindByGenrePaginated {
            genre_id: GenreId(genre_id),
            offset,
            limit,
        },
    )
    .await?;

    // Fetch effective metadata, genres, cast, and crew in parallel batch round-trips.
    let item_ids: Vec<ItemId> = items.iter().map(|i| i.id).collect();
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
    use mariner_core::domain::LibraryId;
    use mariner_core::models::genre::{self as genre_repo, NewGenre, NewMediaItemGenre};
    use mariner_core::models::library::{insert, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::{self, NewMediaMetadata};
    use mariner_core::models::Library;
    use mariner_core::test_support::{now_secs, test_pool};
    use serde_json::Value;
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    fn test_router(pool: SqlitePool) -> Router {
        Router::new()
            .route("/genres", get(list_genres))
            .route("/genres/:id", get(get_genre))
            .route("/genres/:id/items", get(get_genre_items))
            .with_state(pool)
    }

    async fn seed_library(pool: &SqlitePool) -> Library {
        let t = now_secs();
        insert(
            pool,
            &NewLibrary {
                name: format!("test_lib_genre_api_{t}"),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library")
    }

    async fn seed_item(pool: &SqlitePool, library_id: LibraryId) -> ItemId {
        let t = now_secs();
        let item = media_item::insert(
            pool,
            &NewMediaItem {
                library_id,
                path: format!("/tmp/test_{}.mkv", t),
                size: 1024,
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
        item.id
    }

    async fn seed_metadata(pool: &SqlitePool, media_item_id: ItemId, title: &str) {
        let t = now_secs();
        media_metadata::insert(
            pool,
            &NewMediaMetadata {
                media_item_id,
                title: title.to_owned(),
                year: Some(2024),
                runtime: None,
                overview: None,
                poster_url: None,
                provider_id: Some("test".to_owned()),
                provider: Some("stub".to_owned()),
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed metadata");
    }

    async fn seed_genre(pool: &SqlitePool, name: &str) -> mariner_core::models::Genre {
        let t = now_secs();
        genre_repo::insert(
            pool,
            &NewGenre {
                name: name.to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed genre")
    }

    async fn body_json(response: axum::response::Response) -> Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    // -----------------------------------------------------------------------
    // List genres
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn list_genres_returns_empty_array_when_none() {
        let pool = test_pool().await;
        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/genres")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(body.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn list_genres_returns_all_with_item_counts() {
        let pool = test_pool().await;
        let lib = seed_library(&pool).await;
        let item_id = seed_item(&pool, lib.id).await;

        let action = seed_genre(&pool, "Action").await;
        let comedy = seed_genre(&pool, "Comedy").await;

        // Tag the item with both genres.
        let t = now_secs();
        genre_repo::tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: action.id,
                created_at: t,
            },
        )
        .await
        .expect("tag action");
        genre_repo::tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: comedy.id,
                created_at: t,
            },
        )
        .await
        .expect("tag comedy");

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/genres")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let genres = body.as_array().unwrap();
        assert_eq!(genres.len(), 2);

        // Sorted by name: Action, Comedy.
        assert_eq!(genres[0]["name"], "Action");
        assert_eq!(genres[0]["item_count"], 1);
        assert_eq!(genres[1]["name"], "Comedy");
        assert_eq!(genres[1]["item_count"], 1);
    }

    // -----------------------------------------------------------------------
    // Get a single genre
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn get_genre_returns_genre_by_id() {
        let pool = test_pool().await;
        let lib = seed_library(&pool).await;
        let item_id = seed_item(&pool, lib.id).await;

        let genre = seed_genre(&pool, "Sci-Fi").await;
        let t = now_secs();
        genre_repo::tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("tag");

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/genres/{}", genre.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["id"], genre.id.as_i64());
        assert_eq!(body["name"], "Sci-Fi");
        assert_eq!(body["item_count"], 1);
    }

    #[tokio::test]
    async fn get_genre_returns_404_for_nonexistent_id() {
        let pool = test_pool().await;
        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/genres/9999")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
    }

    // -----------------------------------------------------------------------
    // Genre items (paginated)
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn genre_items_returns_paginated_items_with_metadata() {
        let pool = test_pool().await;
        let lib = seed_library(&pool).await;
        let item_id = seed_item(&pool, lib.id).await;
        seed_metadata(&pool, item_id, "Example Title").await;

        let genre = seed_genre(&pool, "Action").await;
        let t = now_secs();
        genre_repo::tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("tag");

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/genres/{}/items", genre.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["offset"], 0);
        assert_eq!(body["limit"], 20);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["title"], "Example Title");
    }

    #[tokio::test]
    async fn genre_items_returns_404_for_nonexistent_genre() {
        let pool = test_pool().await;
        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/genres/9999/items")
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
    async fn genre_items_returns_empty_items_when_no_tags() {
        let pool = test_pool().await;
        let genre = seed_genre(&pool, "EmptyGenre").await;

        let app = test_router(pool);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/genres/{}/items", genre.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 0);
        assert!(body["items"].as_array().unwrap().is_empty());
    }
}
