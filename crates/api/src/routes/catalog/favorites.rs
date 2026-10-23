//! Favorite endpoints — the authenticated viewer's watchlist.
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
use mariner_core::services::FavoriteService;
use mariner_core::ItemId;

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

/// List the viewer's favorites, most recently added first, paginated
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
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params);
    let viewer = auth.viewer(&state.library_service).await?;
    let result = state.favorite_service.list(&viewer, offset, limit).await?;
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
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(item_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    state
        .favorite_service
        .add(&viewer, ItemId::parse_str(&item_id)?)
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
    auth: AuthUser,
    Path(item_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service
        .remove(auth.id(), ItemId::parse_str(&item_id)?)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::write_actor::WriteActorHandle;
    use mariner_core::LibraryType;
    use tower::util::ServiceExt;

    async fn seed_item(handle: &WriteActorHandle, name: &str) -> ItemId {
        let lib = mariner_core::test_support::seed_library(
            handle,
            &format!("test_lib_fav_{name}"),
            LibraryType::Movie,
            "",
        )
        .await;
        let item = mariner_core::test_support::seed_media_item(
            handle,
            &lib.id,
            &format!("/movies/{name}.mkv"),
        )
        .await;
        let t = mariner_core::test_support::now_secs();
        mariner_core::test_support::insert_media_metadata(
            handle,
            &mariner_core::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title(name.to_owned())
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("insert metadata");
        item.id
    }

    #[tokio::test]
    async fn add_list_and_remove_favorite() {
        let (state, token, _db) = authenticated_test_state().await;

        let item_a = seed_item(&_db.handle, "movie_a").await;
        let item_b = seed_item(&_db.handle, "movie_b").await;
        let app = router().with_state(state);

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
        let (state, token, _db) = authenticated_test_state().await;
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
        let (state, token, _db) = authenticated_test_state().await;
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

    /// A favorite in a library the viewer has no grant for is invisible: the
    /// listing (and the toggle itself) must agree with `/browse/favorites`
    /// rather than leaking a revoked library's card.
    #[tokio::test]
    async fn favorites_are_scoped_to_granted_libraries() {
        let db = mariner_core::test_support::test_db().await;
        let granted = mariner_core::test_support::seed_library(
            &db.handle,
            "Granted Movies",
            LibraryType::Movie,
            "",
        )
        .await;
        let hidden = mariner_core::test_support::seed_library(
            &db.handle,
            "Hidden Movies",
            LibraryType::Movie,
            "",
        )
        .await;
        let visible = mariner_core::test_support::seed_media_item(
            &db.handle,
            &granted.id,
            "/movies/visible.mkv",
        )
        .await;
        let concealed = mariner_core::test_support::seed_media_item(
            &db.handle,
            &hidden.id,
            "/movies/hidden.mkv",
        )
        .await;
        let t = mariner_core::test_support::now_secs();
        for (item, title) in [(&visible.id, "Visible"), (&concealed.id, "Concealed")] {
            mariner_core::test_support::insert_media_metadata(
                &db.handle,
                &mariner_core::NewMediaMetadata::builder()
                    .media_item_id(item.clone())
                    .title(title.to_owned())
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .expect("valid metadata"),
            )
            .await
            .expect("insert metadata");
        }

        let (state, token) =
            crate::test_helpers::standard_user_state(&db, std::slice::from_ref(&granted.id), None)
                .await;
        let user_id = state
            .auth_service
            .validate_session(&token)
            .await
            .expect("session")
            .user
            .id;
        // Seed both rows below the service so the *listing* filter is what is
        // under test.
        for item in [&visible.id, &concealed.id] {
            mariner_core::models::favorite::add(
                &db.pool,
                &db.handle,
                user_id.clone(),
                item.clone(),
            )
            .await
            .expect("seed favorite");
        }

        let app = router().with_state(state);

        // The toggle refuses an item in an ungranted library (404, no
        // existence leak).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/favorites/{}", concealed.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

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
        assert_eq!(
            body["total"], 1,
            "only the granted library's favorite: {body}"
        );
        let paths: Vec<_> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["path"].as_str().unwrap_or_default())
            .collect();
        assert!(paths.iter().any(|path| path.contains("visible")));
        assert!(!paths.iter().any(|path| path.contains("hidden")));
    }
}
