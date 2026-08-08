//! Playback endpoints (MAR-025) — resume positions, continue-watching, and
//! TV "next up".
//!
//! All state attaches to the authenticated user (via the [`AuthUser`] extractor,
//! MAR-032).

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{ItemResponse, PlaybackStateResponse};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::ItemId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{BrowseService, PlaybackService, PositionUpdate};
use serde::Deserialize;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Request body for a playback-position update (PUT .../playback-state).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PlaybackUpdateRequest {
    /// Resume position in seconds, fractional.
    pub position_seconds: f64,
    /// Item duration in seconds as reported by the player, fractional.
    pub duration_seconds: f64,
}

/// Routes for the playback resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/items/:id/playback-state",
            get(get_playback_state).put(update_playback_state),
        )
        .route("/api/v1/continue-watching", get(get_continue_watching))
        .route("/api/v1/items/:id/next-up", get(get_next_up))
}

/// Update the default owner's resume position for an item.
///
/// Positions below 5% of the duration create no row (204 — nothing changed);
/// positions at or above 95% flip the row to `completed`. One row per
/// (user, item) pair — repeated calls upsert, never append.
#[utoipa::path(
    put,
    path = "/api/v1/items/{id}/playback-state",
    params(("id" = String, Path, description = "Media item id")),
    request_body = PlaybackUpdateRequest,
    responses(
        (status = 200, description = "Resume state saved", body = PlaybackStateResponse),
        (status = 204, description = "Below the ignore floor — no row created"),
        (status = 422, description = "Non-finite/negative position or non-positive duration", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "playback"
)]
pub async fn update_playback_state(
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<PlaybackUpdateRequest>,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    match playback
        .update_position(
            auth.id(),
            ItemId::parse_str(&id)?,
            body.position_seconds,
            body.duration_seconds,
            restriction(&auth).as_ref(),
        )
        .await?
    {
        PositionUpdate::BelowFloor => Ok(StatusCode::NO_CONTENT.into_response()),
        PositionUpdate::Saved(state) => {
            Ok(Json(PlaybackStateResponse::from_state(&state)).into_response())
        }
    }
}

/// Get the default owner's saved resume position for an item.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/playback-state",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Saved resume state", body = PlaybackStateResponse),
        (status = 404, description = "Item or resume state not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "playback"
)]
pub async fn get_playback_state(
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<PlaybackStateResponse>, ApiError> {
    let state = playback
        .get_state(
            auth.id(),
            ItemId::parse_str(&id)?,
            restriction(&auth).as_ref(),
        )
        .await?
        .ok_or_else(|| {
            mariner_core::models::ModelError::PlaybackStateNotFound(format!(
                "user {}, item {id}",
                auth.id()
            ))
        })?;
    Ok(Json(PlaybackStateResponse::from_state(&state)))
}

/// List in-progress items (position at or above the 5% floor, not completed),
/// most recently updated first, fully enriched.
#[utoipa::path(
    get,
    path = "/api/v1/continue-watching",
    responses(
        (status = 200, description = "In-progress items, most recent first", body = Vec<ItemResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "playback"
)]
pub async fn get_continue_watching(
    State(playback): State<PlaybackService>,
    State(browse): State<BrowseService>,
    auth: AuthUser,
) -> Result<Json<Vec<ItemResponse>>, ApiError> {
    let restriction = restriction(&auth);
    let states = playback
        .continue_watching(auth.id(), restriction.as_ref())
        .await?;
    let item_ids: Vec<ItemId> = states.iter().map(|s| s.media_item_id.clone()).collect();
    let items = browse.get_items_in_order(item_ids).await?;
    let result: Vec<ItemResponse> = items.iter().map(ItemResponse::from_enriched).collect();
    Ok(Json(result))
}

/// Get the next episode after an episode in its show (same season, falling
/// back to the next season). Returns 204 when there is no next episode
/// (end of show, or the item is not an episode).
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/next-up",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "The next episode", body = ItemResponse),
        (status = 204, description = "No next episode"),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "playback"
)]
pub async fn get_next_up(
    State(playback): State<PlaybackService>,
    State(browse): State<BrowseService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    let restriction = restriction(&auth);
    match playback
        .next_up(ItemId::parse_str(&id)?, restriction.as_ref())
        .await?
    {
        Some(next) => {
            let enriched = browse.get_item(next.id, restriction.as_ref()).await?;
            Ok(Json(ItemResponse::from_enriched(&enriched)).into_response())
        }
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

/// The effective content restriction for the authenticated session (MAR-034).
fn restriction(auth: &AuthUser) -> Option<ContentRestriction> {
    ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    )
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
    use mariner_core::domain::ItemId;
    use mariner_core::models::library::{insert, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::tv_season::{self, NewTvSeason};
    use mariner_core::models::tv_show::{self, NewTvShow};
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
                name: format!("test_lib_playback_{name}"),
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
    async fn update_position_then_get_state_and_continue_watching() {
        let pool = test_pool().await;
        let item = seed_item(&pool, "movie_a").await;
        let item_id = item;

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

        // Save a position at 50% of a 100s duration.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/playback-state"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(
                        r#"{"position_seconds":50.0,"duration_seconds":100.0}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["position_seconds"], 50.0);
        assert!(!body["completed"].as_bool().unwrap());

        // GET returns the saved state.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/playback-state"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["position_seconds"], 50.0);

        // Continue-watching lists it, enriched.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/continue-watching")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert_eq!(body[0]["id"], item_id.to_string());
    }

    #[tokio::test]
    async fn position_below_ignore_floor_is_noop() {
        let pool = test_pool().await;
        let item = seed_item(&pool, "movie_b").await;
        let item_id = item;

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

        // 2% of 100s — below the 5% floor.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/playback-state"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(
                        r#"{"position_seconds":2.0,"duration_seconds":100.0}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        // No state row exists.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/playback-state"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn completion_threshold_flips_completed_and_drops_from_continue_watching() {
        let pool = test_pool().await;
        let item = seed_item(&pool, "movie_c").await;
        let item_id = item;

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

        // 99% — at/above the 95% completion threshold.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/playback-state"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(
                        r#"{"position_seconds":99.0,"duration_seconds":100.0}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(body["completed"].as_bool().unwrap());

        // Not in continue-watching anymore.
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/continue-watching")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert!(body.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn next_up_returns_episode_then_204_at_end() {
        let pool = test_pool().await;

        let t = now_secs();
        let lib = insert(
            &pool,
            &NewLibrary {
                name: "TV Playback".to_owned(),
                r#type: LibraryType::Tv,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library");
        let show = tv_show::insert(
            &pool,
            &NewTvShow {
                library_id: lib.id.clone(),
                title: "Serial".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed show");
        let season = tv_season::insert(
            &pool,
            &NewTvSeason {
                show_id: show.id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed season");

        let ep1 = media_item::insert(
            &pool,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/tv/serial/s01e01.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(Some(season.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid episode"),
        )
        .await
        .expect("seed ep1");
        let ep2 = media_item::insert(
            &pool,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path("/tv/serial/s01e02.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(Some(season.id))
                .episode_number(Some(2))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid episode"),
        )
        .await
        .expect("seed ep2");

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

        // Next up after ep1 is ep2.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}/next-up", ep1.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["id"], ep2.id.to_string());
        assert_eq!(body["episode_number"], 2);

        // Next up after ep2 (last episode) is 204.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}/next-up", ep2.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }
}
