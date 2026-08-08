//! Genre browsing endpoints — list, detail, and paginated items.
//!
//! Every response uses DTOs distinct from internal domain structs so that
//! future schema changes don't become API-breaking changes.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{GenreResponse, PaginatedItemsResponse};
use crate::routes::pagination::{clamp_pagination, PaginationParams};
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::GenreId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{BrowseService, GenreService};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the genres resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/genres", get(list_genres))
        .route("/api/v1/genres/:id", get(get_genre))
        .route("/api/v1/genres/:id/items", get(get_genre_items))
}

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
    State(service): State<GenreService>,
    _auth: AuthUser,
) -> Result<Json<Vec<GenreResponse>>, ApiError> {
    let genres = service.list_all().await?;

    let result = genres
        .iter()
        .map(|g| GenreResponse::from_genre(&g.genre, g.item_count))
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
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "genres"
)]
pub async fn get_genre(
    State(service): State<GenreService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<GenreResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let g = service
        .get_by_id(GenreId::parse_str(&id)?, restriction.as_ref())
        .await?;

    Ok(Json(GenreResponse::from_genre(&g.genre, g.item_count)))
}

/// Get paginated media items tagged with a genre.
///
/// Each item includes effective metadata (provider values with any manual
/// overrides layered on top). Items are ordered by path.
#[utoipa::path(
    get,
    path = "/api/v1/genres/{id}/items",
    params(
        ("id" = String, Path, description = "Genre id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated items with effective metadata", body = PaginatedItemsResponse),
        (status = 404, description = "Genre not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "genres"
)]
pub async fn get_genre_items(
    State(service): State<BrowseService>,
    auth: AuthUser,
    Path(genre_id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let result = service
        .list_genre_items(
            GenreId::parse_str(&genre_id)?,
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
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::domain::{ItemId, LibraryId};
    use mariner_core::models::genre::{self as genre_repo, NewGenre, NewMediaItemGenre};
    use mariner_core::models::library::{insert, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::{self, NewMediaMetadata};
    use mariner_core::models::Library;
    use mariner_core::test_support::{now_secs, test_pool};
    use serde_json::Value;
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn seed_library(pool: &SqlitePool) -> Library {
        let t = now_secs();
        insert(
            pool,
            &NewLibrary {
                name: format!("test_lib_genre_api_{t}"),
                r#type: LibraryType::Movie,
                path: String::new(),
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
            &NewMediaItem::builder()
                .library_id(library_id)
                .path(format!("/tmp/test_{}.mkv", t))
                .size(1024)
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
        item.id
    }

    async fn seed_metadata(pool: &SqlitePool, media_item_id: ItemId, title: &str) {
        let t = now_secs();
        media_metadata::insert(
            pool,
            &NewMediaMetadata::builder()
                .media_item_id(media_item_id)
                .title(title.to_owned())
                .year(Some(2024))
                .runtime(None)
                .overview(None)
                .poster_url(None)
                .provider_id(Some("test".to_owned()))
                .provider(Some("stub".to_owned()))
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
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres")
                    .header("cookie", format!("mariner_session={token}"))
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
                media_item_id: item_id.clone(),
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
                    .uri("/api/v1/genres")
                    .header("cookie", format!("mariner_session={token}"))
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
                genre_id: genre.id.clone(),
                created_at: t,
            },
        )
        .await
        .expect("tag");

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
                    .uri(format!("/api/v1/genres/{}", genre.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["id"], genre.id.to_string());
        assert_eq!(body["name"], "Sci-Fi");
        assert_eq!(body["item_count"], 1);
    }

    #[tokio::test]
    async fn get_genre_returns_404_for_nonexistent_id() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres/00000000-0000-4000-8000-000000000000")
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

    // -----------------------------------------------------------------------
    // Genre items (paginated)
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn genre_items_returns_paginated_items_with_metadata() {
        let pool = test_pool().await;
        let lib = seed_library(&pool).await;
        let item_id = seed_item(&pool, lib.id).await;
        seed_metadata(&pool, item_id.clone(), "Example Title").await;

        let genre = seed_genre(&pool, "Action").await;
        let t = now_secs();
        genre_repo::tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id.clone(),
                created_at: t,
            },
        )
        .await
        .expect("tag");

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
                    .uri(format!("/api/v1/genres/{}/items", genre.id))
                    .header("cookie", format!("mariner_session={token}"))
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
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/genres/00000000-0000-4000-8000-000000000000/items")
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
    async fn genre_items_returns_empty_items_when_no_tags() {
        let pool = test_pool().await;
        let genre = seed_genre(&pool, "EmptyGenre").await;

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
                    .uri(format!("/api/v1/genres/{}/items", genre.id))
                    .header("cookie", format!("mariner_session={token}"))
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
