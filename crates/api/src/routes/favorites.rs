//! Favorite endpoints (MAR-022) — the default owner's watchlist.
//!
//! Add/remove are idempotent toggles; listing is paginated and fully
//! enriched. Every `ItemResponse` across the API also carries the
//! `favorited` flag (batch-populated by the shared enrichment path).

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::PaginatedItemsResponse;
use crate::routes::pagination::{clamp_pagination, PaginationParams};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use mariner_core::domain::ItemId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::FavoriteService;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the favorites resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/favorites", get(list_favorites))
        .route(
            "/api/v1/favorites/:itemId",
            put(add_favorite).delete(remove_favorite),
        )
}

/// List the default owner's favorites, most recently added first, paginated
/// and fully enriched.
#[utoipa::path(
    get,
    path = "/api/v1/favorites",
    params(
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated favorites with effective metadata", body = PaginatedItemsResponse),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "favorites"
)]
pub async fn list_favorites(
    State(service): State<FavoriteService>,
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let result = service.list(offset, limit, restriction.as_ref()).await?;
    Ok(Json(PaginatedItemsResponse::from_result(result)))
}

/// Add a media item to the watchlist. Idempotent — a duplicate add succeeds.
#[utoipa::path(
    put,
    path = "/api/v1/favorites/{itemId}",
    params(("itemId" = String, Path, description = "Media item id")),
    responses(
        (status = 204, description = "Item favorited (or already favorited)"),
        (status = 404, description = "Media item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "favorites"
)]
pub async fn add_favorite(
    State(service): State<FavoriteService>,
    auth: AuthUser,
    Path(item_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    service
        .add(ItemId::parse_str(&item_id)?, restriction.as_ref())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Remove a media item from the watchlist. Idempotent.
#[utoipa::path(
    delete,
    path = "/api/v1/favorites/{itemId}",
    params(("itemId" = String, Path, description = "Media item id")),
    responses(
        (status = 204, description = "Item unfavorited (or was never favorited)"),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "favorites"
)]
pub async fn remove_favorite(
    State(service): State<FavoriteService>,
    _auth: AuthUser,
    Path(item_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service.remove(ItemId::parse_str(&item_id)?).await?;
    Ok(StatusCode::NO_CONTENT)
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
    use mariner_core::models::library::{insert, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::test_support::{now_secs, test_pool};
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn seed_item(pool: &SqlitePool, name: &str) -> ItemId {
        let t = now_secs();
        let lib = insert(
            pool,
            &NewLibrary {
                name: format!("test_lib_fav_{name}"),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library");
        let item = media_item::insert(
            pool,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path(format!("/movies/{name}.mkv"))
                .size(1_000)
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

    #[tokio::test]
    async fn add_list_and_remove_favorite() {
        let pool = test_pool().await;

        let item_a = seed_item(&pool, "movie_a").await;
        let item_b = seed_item(&pool, "movie_b").await;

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

        // Add both.
        for item in [item_a.clone(), item_b.clone()] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri(format!("/api/v1/favorites/{item}"))
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
        }

        // Duplicate add is a no-op.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/favorites/{item_a}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        // Listing shows both, newest first (b was added after a).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/favorites")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 2);
        assert!(body["items"][0]["favorited"].as_bool().unwrap());
        let paths: Vec<_> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["path"].as_str().unwrap())
            .collect();
        assert!(
            paths.iter().any(|p| p.contains("movie_a")),
            "movie_a must be in the favorites list: {paths:?}"
        );
        assert!(
            paths.iter().any(|p| p.contains("movie_b")),
            "movie_b must be in the favorites list: {paths:?}"
        );

        // Remove one.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/favorites/{item_a}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/favorites")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
    }

    #[tokio::test]
    async fn add_favorite_returns_404_for_nonexistent_item() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/favorites/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn list_favorites_returns_empty_when_none() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/favorites")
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
