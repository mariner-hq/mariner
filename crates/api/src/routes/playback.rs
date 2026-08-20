//! Playback endpoints — resume positions, continue-watching, and
//! TV "next up".
//!
//! All state attaches to the authenticated user (via the [`AuthUser`] extractor).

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
use std::collections::HashMap;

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
            auth.is_admin(),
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
            auth.is_admin(),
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
        (status = 200, description = "In-progress items, most recent first, each with its saved resume position", body = Vec<ItemResponse>),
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
        .continue_watching(auth.id(), auth.is_admin(), restriction.as_ref())
        .await?;
    // Join states to items by id, never by position: `get_items_in_order`
    // skips ids that no longer resolve, so a positional zip would silently
    // attach one item's resume position to the next item.
    let state_by_id: HashMap<ItemId, &mariner_core::models::PlaybackState> = states
        .iter()
        .map(|s| (s.media_item_id.clone(), s))
        .collect();
    let item_ids: Vec<ItemId> = states.iter().map(|s| s.media_item_id.clone()).collect();
    let items = browse.get_items_in_order(item_ids, Some(auth.id())).await?;
    let result: Vec<ItemResponse> = items
        .iter()
        .filter_map(|item| {
            let state = state_by_id.get(&item.item.id)?;
            Some(
                ItemResponse::from_enriched(item)
                    .with_playback_position(state.position_seconds, state.duration_seconds),
            )
        })
        .collect();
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
        .next_up(
            auth.id(),
            ItemId::parse_str(&id)?,
            auth.is_admin(),
            restriction.as_ref(),
        )
        .await?
    {
        Some(next) => {
            let enriched = browse
                .get_item(
                    next.id,
                    restriction.as_ref(),
                    Some(auth.id()),
                    auth.is_admin(),
                )
                .await?;
            Ok(Json(ItemResponse::from_enriched(&enriched)).into_response())
        }
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

/// The effective content restriction for the authenticated session.
fn restriction(auth: &AuthUser) -> Option<ContentRestriction> {
    ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::domain::ItemId;
    use mariner_core::models::library::LibraryType;
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::test_support::now_secs;
    use mariner_core::write_actor::WriteActorHandle;
    use std::collections::HashMap;
    use tower::util::ServiceExt;

    async fn seed_item(handle: &WriteActorHandle, name: &str) -> ItemId {
        let lib = mariner_core::test_support::seed_library(
            handle,
            &format!("test_lib_playback_{name}"),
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
        item.id
    }

    #[tokio::test]
    async fn update_position_then_get_state_and_continue_watching() {
        let (state, token, _db) = authenticated_test_state().await;
        let item = seed_item(&_db.handle, "movie_a").await;
        let item_id = item;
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
        assert_eq!(body[0]["position_seconds"], 50.0);
        assert_eq!(body[0]["duration_seconds"], 100.0);
    }

    #[tokio::test]
    async fn continue_watching_pairs_each_item_with_its_own_position() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        // Three in-progress items with distinct positions — the response must
        // pair each item with its own state, never a neighbor's (states are
        // joined to items by id, most recently updated first).
        let first = seed_item(&_db.handle, "movie_first").await;
        let second = seed_item(&_db.handle, "movie_second").await;
        let third = seed_item(&_db.handle, "movie_third").await;

        for (item_id, position) in [(&first, 10.0), (&second, 20.0), (&third, 30.0)] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri(format!("/api/v1/items/{item_id}/playback-state"))
                        .header("content-type", "application/json")
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::from(format!(
                            r#"{{"position_seconds":{position},"duration_seconds":100.0}}"#
                        )))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
        }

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
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let items = body.as_array().unwrap();
        assert_eq!(items.len(), 3);

        let by_id: HashMap<String, f64> = items
            .iter()
            .map(|i| {
                (
                    i["id"].as_str().expect("item id").to_owned(),
                    i["position_seconds"].as_f64().expect("position"),
                )
            })
            .collect();
        assert_eq!(by_id.get(&third.to_string()), Some(&30.0));
        assert_eq!(by_id.get(&second.to_string()), Some(&20.0));
        assert_eq!(by_id.get(&first.to_string()), Some(&10.0));
    }

    #[tokio::test]
    async fn position_below_ignore_floor_is_noop() {
        let (state, token, _db) = authenticated_test_state().await;
        let item = seed_item(&_db.handle, "movie_b").await;
        let item_id = item;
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
        let (state, token, _db) = authenticated_test_state().await;
        let item = seed_item(&_db.handle, "movie_c").await;
        let item_id = item;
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
        let (state, token, _db) = authenticated_test_state().await;

        let t = now_secs();
        let lib = mariner_core::test_support::seed_library(
            &_db.handle,
            "TV Playback",
            LibraryType::Tv,
            "",
        )
        .await;
        let show =
            mariner_core::test_support::seed_tv_show(&_db.handle, &lib.id, "Serial", None).await;
        let season = mariner_core::test_support::seed_tv_season(&_db.handle, &show.id, 1).await;

        let ep1 = media_item::insert(
            &_db.handle,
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
            &_db.handle,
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
