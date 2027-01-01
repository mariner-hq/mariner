//! Playback endpoints — resume positions, continue-watching, and TV "next up".
//! All state attaches to the authenticated user (via the [`AuthUser`] extractor).

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{ItemResponse, ItemSummaryResponse, PlaybackStateResponse};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::ItemId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::playback::EpisodeDirection;
use mariner_core::services::{ItemService, PlaybackService, PositionUpdate};
use serde::Deserialize;
use std::collections::HashMap;

pub mod sync;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Request body for a playback-position update (PUT.../playback-state).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PlaybackUpdateRequest {
    /// Resume position in seconds, fractional.
    pub position_seconds: f64,
    /// Item duration in seconds as reported by the player, fractional.
    pub duration_seconds: f64,
}

/// Routes for the playback resource.
pub fn router() -> Router<crate::AppState> {
    sync::router()
        .route(
            "/api/v1/items/:id/playback-state",
            get(get_playback_state).put(update_playback_state),
        )
        .route("/api/v1/continue-watching", get(get_continue_watching))
        .route("/api/v1/items/:id/next-up", get(get_next_up))
        .route(
            "/api/v1/items/:id/previous-episode",
            get(get_previous_episode),
        )
}

/// Update the viewer's resume position for an item.
///
/// Positions below the profile minimum (default 5%) change nothing (204);
/// the profile completion threshold (default 95%) is inclusive. One row per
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

/// Get the viewer's saved resume position for an item.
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
            mariner_core::ModelError::PlaybackStateNotFound(format!(
                "user {}, item {id}",
                auth.id()
            ))
        })?;
    Ok(Json(PlaybackStateResponse::from_state(&state)))
}

/// List in-progress items (at or above the profile minimum, not completed),
/// most recently updated first, as card summaries with their saved resume
/// position.
#[utoipa::path(
    get,
    path = "/api/v1/continue-watching",
    responses(
        (status = 200, description = "In-progress card summaries, most recent first, each with its saved resume position", body = Vec<ItemSummaryResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "playback"
)]
pub async fn get_continue_watching(
    State(playback): State<PlaybackService>,
    State(item_service): State<ItemService>,
    auth: AuthUser,
) -> Result<Json<Vec<ItemSummaryResponse>>, ApiError> {
    let restriction = restriction(&auth);
    let states = playback
        .continue_watching(auth.id(), auth.is_admin(), restriction.as_ref())
        .await?;
    // Join states to items by id, never by position: `get_items_in_order` skips ids that
    // no longer resolve, so a positional zip would attach a resume position to the wrong item.
    let state_by_id: HashMap<ItemId, &mariner_core::PlaybackState> = states
        .iter()
        .map(|s| (s.media_item_id.clone(), s))
        .collect();
    let item_ids: Vec<ItemId> = states.iter().map(|s| s.media_item_id.clone()).collect();
    let items = item_service
        .get_items_in_order(item_ids, Some(auth.id()))
        .await?;
    let result: Vec<ItemSummaryResponse> = items
        .iter()
        .filter(|item| item.has_presentable_title())
        .filter_map(|item| {
            let state = state_by_id.get(&item.item.id)?;
            Some(
                ItemSummaryResponse::from_summary_localized(item, &auth.ui_language)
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
    State(item_service): State<ItemService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    episode_response(playback, item_service, auth, id, EpisodeDirection::Next).await
}

/// Return the preceding episode, crossing seasons and skipping missing files.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/previous-episode",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "The previous episode", body = ItemResponse),
        (status = 204, description = "No previous episode"),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "playback"
)]
pub async fn get_previous_episode(
    State(playback): State<PlaybackService>,
    State(item_service): State<ItemService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    episode_response(playback, item_service, auth, id, EpisodeDirection::Previous).await
}

async fn episode_response(
    playback: PlaybackService,
    item_service: ItemService,
    auth: AuthUser,
    id: String,
    direction: EpisodeDirection,
) -> Result<impl IntoResponse, ApiError> {
    let restriction = restriction(&auth);
    match playback
        .adjacent_episode(
            auth.id(),
            ItemId::parse_str(&id)?,
            auth.is_admin(),
            restriction.as_ref(),
            direction,
        )
        .await?
    {
        Some(next) => {
            let enriched = item_service
                .get_item(
                    next.id,
                    restriction.as_ref(),
                    Some(auth.id()),
                    auth.is_admin(),
                )
                .await?;
            Ok(Json(ItemResponse::from_enriched_localized(
                &enriched,
                &auth.ui_language,
            ))
            .into_response())
        }
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

/// The effective content restriction for the authenticated session.
fn restriction(auth: &AuthUser) -> Option<ContentRestriction> {
    ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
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
    use mariner_core::LibraryType;
    use mariner_core::test_support::now_secs;
    use mariner_core::write_actor::WriteActorHandle;
    use mariner_core::{ItemId, PlaybackMutationId};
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
        mariner_core::test_support::seed_media_metadata(handle, &item.id, name).await;
        item.id
    }

    fn sync_request(token: &str, item: &ItemId, body: Option<serde_json::Value>) -> Request<Body> {
        Request::builder()
            .method(if body.is_some() { "PUT" } else { "GET" })
            .uri(format!("/api/v1/items/{item}/playback-sync"))
            .header("content-type", "application/json")
            .header("cookie", format!("mariner_session={token}"))
            .body(body.map_or_else(Body::empty, |v| Body::from(v.to_string())))
            .unwrap()
    }

    #[tokio::test]
    async fn sync_normalizes_legacy_anchors_without_rewriting_history() {
        use serde_json::json;
        let (state, token, db) = authenticated_test_state().await;
        let app = router().with_state(state.clone());
        let item = seed_item(&db.handle, "anchors").await;
        let read = async || {
            body_json(
                app.clone()
                    .oneshot(sync_request(&token, &item, None))
                    .await
                    .unwrap(),
            )
            .await
        };
        let user =
            mariner_core::UserId::parse_str(read().await["viewer_id"].as_str().unwrap()).unwrap();
        for completed in [false, true] {
            if completed {
                state
                    .playback_service
                    .update_position(user.clone(), item.clone(), 98.0, 100.0, true, None)
                    .await
                    .unwrap();
            }
            for (position, duration, expected) in
                [(150.0, 100.0, 0.0), (21.0, 0.0, 0.0), (100.0, 100.0, 100.0)]
            {
                state
                    .playback_service
                    .start_session(
                        user.clone(),
                        item.clone(),
                        mariner_core::services::PlaybackSessionOptions {
                            position_seconds: position,
                            duration_seconds: duration,
                        },
                        true,
                        None,
                    )
                    .await
                    .unwrap();
                let current = read().await;
                let sync = &current["state"];
                assert_eq!(sync["position_seconds"], expected);
                assert_eq!(sync["duration_seconds"], duration);
                assert_eq!(sync["completed"], completed);
                let mut legacy = sync_request(&token, &item, None);
                *legacy.uri_mut() = format!("/api/v1/items/{item}/playback-state")
                    .parse()
                    .unwrap();
                let raw = body_json(app.clone().oneshot(legacy).await.unwrap()).await;
                assert_eq!(raw["position_seconds"], position);
                assert_eq!(raw["updated_at"], sync["updated_at"]);
                let stale = json!({"intent":"progress","base_revision":0,"mutation_id":PlaybackMutationId::new(),"position_seconds":31,"duration_seconds":100});
                let conflict = body_json(
                    app.clone()
                        .oneshot(sync_request(&token, &item, Some(stale)))
                        .await
                        .unwrap(),
                )
                .await;
                assert_eq!(conflict["state"], *sync);
                let batch = Request::builder()
                    .method("POST")
                    .uri("/api/v1/playback-sync/snapshots")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(json!({"item_ids":[item]}).to_string()))
                    .unwrap();
                let result = body_json(app.clone().oneshot(batch).await.unwrap()).await;
                assert_eq!(result["items"][0]["snapshot"], current);
            }
        }
    }

    #[tokio::test]
    async fn sync_binds_late_mutations_to_the_launch_account_before_item_lookup() {
        use mariner_core::test_support;
        use serde_json::json;
        let (state, admin, db) = authenticated_test_state().await;
        let library =
            test_support::seed_library(&db.handle, "shared", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&db.handle, &library.id, "/shared.mkv")
            .await
            .id;
        let denied = seed_item(&db.handle, "private").await;
        let (_, viewer) = crate::test_helpers::standard_user_state(&db, &[library.id], None).await;
        let app = router().with_state(state);
        let read = async |token: &str| {
            body_json(
                app.clone()
                    .oneshot(sync_request(token, &item, None))
                    .await
                    .unwrap(),
            )
            .await
        };
        let launch = read(&admin).await;
        assert_ne!(launch["viewer_id"], read(&viewer).await["viewer_id"]);
        for id in [&item, &denied] {
            let body = json!({"intent":"progress","expected_viewer":launch["viewer_id"],"base_revision":0,
                "mutation_id":PlaybackMutationId::new(),"position_seconds":31,"duration_seconds":100});
            let response = app
                .clone()
                .oneshot(sync_request(&viewer, id, Some(body)))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::CONFLICT);
            assert!(body_json(response).await.get("state").is_none());
        }
        for token in [&admin, &viewer] {
            assert_eq!(read(token).await["revision"], 0);
        }
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/playback-sync/snapshots")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={viewer}"))
                    .body(Body::from(json!({"item_ids":[denied,item]}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let result = body_json(response).await;
        assert!(result["items"][0]["snapshot"].is_null());
        assert_eq!(result["items"][1]["snapshot"]["revision"], 0);
    }

    async fn assert_json_rejection(response: axum::response::Response) {
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            response.headers()["content-type"],
            "text/plain; charset=utf-8"
        );
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        assert!(body.starts_with(b"Failed to deserialize"));
    }

    #[tokio::test]
    async fn snapshots_bound_canonical_ids_and_distinguish_reset_from_unavailable() {
        use serde_json::json;
        let (state, token, db) = authenticated_test_state().await;
        let app = router().with_state(state);
        let item = seed_item(&db.handle, "batch").await;
        let unseen = seed_item(&db.handle, "virgin").await;
        let missing = ItemId::new();
        let batch = async |ids: serde_json::Value| {
            app.clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/playback-sync/snapshots")
                        .header("content-type", "application/json")
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::from(json!({"item_ids":ids}).to_string()))
                        .unwrap(),
                )
                .await
                .unwrap()
        };
        let update = async |body| {
            body_json(
                app.clone()
                    .oneshot(sync_request(&token, &item, Some(body)))
                    .await
                    .unwrap(),
            )
            .await
        };
        let saved = update(json!({"intent":"progress","position_seconds":98,"duration_seconds":100,"mutation_id":PlaybackMutationId::new()})).await;
        assert_json_rejection(batch(json!(false)).await).await;
        let response = batch(json!([missing, item, unseen])).await;
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let result = body_json(response).await;
        assert_eq!(result["version"], 1);
        assert_eq!(
            result["items"][0],
            json!({"media_item_id":missing,"snapshot":null})
        );
        assert_eq!(result["items"][1]["snapshot"]["state"], saved["state"]);
        assert_eq!(result["items"][2]["snapshot"]["revision"], 0);
        update(json!({"intent":"reset","base_revision":1,"mutation_id":PlaybackMutationId::new()}))
            .await;
        let reset = body_json(batch(json!([item])).await).await;
        assert_eq!(reset["items"][0]["snapshot"]["revision"], 2);
        assert!(reset["items"][0]["snapshot"]["state"].is_null());
        let mut ids = (0..50).map(|_| ItemId::new()).collect::<Vec<_>>();
        assert_eq!(batch(json!(ids)).await.status(), StatusCode::OK);
        ids.push(ItemId::new());
        for invalid in [
            json!([]),
            json!(ids),
            json!([item, item.as_str().to_uppercase()]),
            json!(["bad"]),
        ] {
            assert_eq!(
                batch(invalid).await.status(),
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        assert_eq!(
            batch(json!(["a".repeat(4096)])).await.status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    #[tokio::test]
    async fn sync_fences_legacy_completion_replay_and_reset() {
        use serde_json::json;
        let (state, token, db) = authenticated_test_state().await;
        let item = seed_item(&db.handle, "replay").await;
        let app = router().with_state(state);
        let send = async |body| {
            let response = app
                .clone()
                .oneshot(sync_request(&token, &item, body))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            body_json(response).await
        };
        let current = send(None).await;
        let viewer = current["viewer_id"].as_str().unwrap();
        assert_eq!(
            current,
            json!({"viewer_id":viewer,"version":1,"revision":0,"state":null,"outcome":"current","batch_limit":50,"transport_read_only":true})
        );
        let progress = |base: Option<i64>, pos: f64, intent: &str| {
            json!({
                "base_revision":base, "position_seconds":pos,"duration_seconds":100.0,
                "mutation_id": PlaybackMutationId::new().to_string(), "intent":intent
            })
        };
        assert_eq!(
            send(Some(progress(None, 4.99, "progress"))).await["outcome"],
            "below_floor"
        );
        let first = progress(None, 5.0, "progress");
        let saved = send(Some(first.clone())).await;
        assert_eq!(saved["revision"], 1);
        assert_eq!(saved["state"]["position_seconds"], 5.0);
        let mut legacy = sync_request(
            &token,
            &item,
            Some(json!({
                "position_seconds":95.0,"duration_seconds":100.0
            })),
        );
        *legacy.uri_mut() = format!("/api/v1/items/{item}/playback-state")
            .parse()
            .unwrap();
        assert_eq!(
            app.clone().oneshot(legacy).await.unwrap().status(),
            StatusCode::OK
        );
        for stale in [
            first,
            progress(Some(1), 90.0, "progress"),
            progress(Some(2), 25.0, "progress"),
            progress(Some(1), 10.0, "replay"),
        ] {
            let conflict = send(Some(stale)).await;
            assert_eq!(conflict["outcome"], "conflict");
            assert_eq!(conflict["revision"], 2);
            assert_eq!(conflict["state"]["completed"], true);
        }
        let replay = progress(Some(2), 10.0, "replay");
        let reopened = send(Some(replay.clone())).await;
        assert_eq!(reopened["state"]["completed"], false);
        assert_eq!(reopened["revision"], 3);
        assert_eq!(send(Some(replay.clone())).await["outcome"], "duplicate");
        let mut changed = replay;
        changed["position_seconds"] = json!(22.0);
        assert_eq!(send(Some(changed)).await["outcome"], "conflict");
        let reset = json!({"mutation_id": PlaybackMutationId::new().to_string(), "base_revision":3,"intent":"reset"});
        assert_eq!(
            send(Some(reset.clone())).await,
            json!({"viewer_id":viewer,"version":1,"revision":4,"state":null,"outcome":"applied","batch_limit":50,"transport_read_only":true})
        );
        assert_eq!(send(Some(reset)).await["outcome"], "duplicate");
        assert_eq!(
            send(Some(progress(None, 100.0, "progress"))).await["outcome"],
            "conflict"
        );
        assert_eq!(
            send(Some(progress(Some(3), 100.0, "progress"))).await["outcome"],
            "conflict"
        );
        let completed = send(Some(progress(Some(4), 95.0, "progress"))).await;
        assert_eq!(completed["state"]["completed"], true);
        assert_eq!(completed["revision"], 5);
    }

    #[tokio::test]
    async fn sync_manual_watched_fences_old_saves_and_preserves_credit_on_reset() {
        use serde_json::json;
        let (state, token, db) = authenticated_test_state().await;
        let item = seed_item(&db.handle, "manual").await;
        let app = router().with_state(state.clone());
        let send = async |body| {
            let response = app
                .clone()
                .oneshot(sync_request(&token, &item, body))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            body_json(response).await
        };
        let initial = send(None).await;
        let viewer = initial["viewer_id"].as_str().unwrap();
        let action = |intent: &str, base: i64| {
            json!({"intent":intent, "base_revision":base,
            "expected_viewer":viewer, "mutation_id":PlaybackMutationId::new()})
        };
        let first = action("watched", 0);
        let marked = send(Some(first.clone())).await;
        assert_eq!(marked["state"]["completed"], true);
        assert_eq!(marked["state"]["duration_seconds"], 0.0);
        assert_eq!(send(Some(first)).await["outcome"], "duplicate");
        assert_eq!(send(Some(action("watched", 1))).await["revision"], 2);
        assert!(send(Some(action("reset", 2))).await["state"].is_null());
        let progress = |base| {
            json!({"intent":"progress","base_revision":base,
            "mutation_id":PlaybackMutationId::new(), "position_seconds":30.0,"duration_seconds":100.0})
        };
        assert_eq!(send(Some(progress(0))).await["outcome"], "conflict");
        assert_eq!(send(Some(progress(3))).await["outcome"], "applied");
        let watched = send(Some(action("watched", 4))).await;
        assert_eq!(watched["state"]["position_seconds"], 100.0);
        assert_eq!(send(Some(progress(4))).await["outcome"], "conflict");
        assert!(send(Some(action("reset", 5))).await["state"].is_null());
        let stats = state
            .user_service
            .watch_stats(mariner_core::UserId::parse_str(viewer).unwrap())
            .await
            .unwrap();
        assert_eq!((stats.total_plays, stats.total_watched_seconds), (2, 100));
    }

    #[tokio::test]
    async fn sync_orders_online_starts_but_claims_only_on_an_eligible_save() {
        use serde_json::json;
        let (state, token, db) = authenticated_test_state().await;
        let item = seed_item(&db.handle, "ordered").await;
        let app = router().with_state(state);
        let launch = async || {
            let mut req = sync_request(&token, &item, None);
            *req.method_mut() = axum::http::Method::POST;
            let result = body_json(app.clone().oneshot(req).await.unwrap()).await;
            assert!(result["launch_id"].is_string());
            result["launch_id"].clone()
        };
        let save = async |id: &serde_json::Value, base: i64, pos: f64| {
            let body = json!({"base_revision":base,"launch_id":id,"mutation_id":PlaybackMutationId::new(),
                "intent":"progress","position_seconds":pos,"duration_seconds":603.0});
            body_json(
                app.clone()
                    .oneshot(sync_request(&token, &item, Some(body)))
                    .await
                    .unwrap(),
            )
            .await
        };
        let a = launch().await;
        let b = launch().await;
        assert_eq!(save(&b, 0, 20.0).await["outcome"], "below_floor");
        assert_eq!(save(&a, 0, 60.0).await["revision"], 1);
        assert_eq!(save(&a, 1, 80.0).await["revision"], 2);
        assert_eq!(save(&b, 0, 30.15).await["revision"], 3);
        assert_eq!(save(&a, 3, 200.0).await["outcome"], "conflict");
        let c = launch().await;
        let d = launch().await;
        assert_eq!(save(&d, 3, 90.0).await["revision"], 4);
        assert_eq!(save(&c, 3, 120.0).await["outcome"], "conflict");
        for _ in 0..10 {
            launch().await;
        }
        assert_eq!(save(&d, 4, 50.0).await["revision"], 5);
        let pending = launch().await;
        let reset =
            json!({"intent":"reset","mutation_id":PlaybackMutationId::new(),"base_revision":5});
        let response = app
            .clone()
            .oneshot(sync_request(&token, &item, Some(reset)))
            .await
            .unwrap();
        assert_eq!(body_json(response).await["revision"], 6);
        assert_eq!(save(&pending, 5, 120.0).await["outcome"], "conflict");
    }

    #[tokio::test]
    async fn sync_concurrent_retries_and_devices_have_one_winner() {
        use serde_json::json;
        let (state, token, db) = authenticated_test_state().await;
        let item = seed_item(&db.handle, "race").await;
        let app = router().with_state(state);
        let send = async |body| {
            let response = app
                .clone()
                .oneshot(sync_request(&token, &item, Some(body)))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            body_json(response).await
        };
        let reset = json!({"base_revision":0,"mutation_id": PlaybackMutationId::new().to_string(),"intent":"reset"});
        let (a, b) = tokio::join!(send(reset.clone()), send(reset));
        assert_eq!(a["revision"], 1);
        assert_eq!(b["revision"], 1);
        let outcomes = [&a["outcome"], &b["outcome"]];
        assert!(outcomes.contains(&&json!("applied")) && outcomes.contains(&&json!("duplicate")));
        let update = |pos| {
            json!({"base_revision":1,"mutation_id":PlaybackMutationId::new().to_string(),
            "intent":"progress","position_seconds":pos,"duration_seconds":100.0})
        };
        let (a, b) = tokio::join!(send(update(20)), send(update(80)));
        assert_eq!(a["revision"], 2);
        assert_eq!(a["state"], b["state"]);
        let outcomes = [&a["outcome"], &b["outcome"]];
        assert!(outcomes.contains(&&json!("applied")) && outcomes.contains(&&json!("conflict")));
    }

    #[tokio::test]
    async fn sync_rejects_bad_inputs_and_unavailable_items() {
        use serde_json::json;
        let (state, token, db) = authenticated_test_state().await;
        let item = seed_item(&db.handle, "invalid").await;
        let app = router().with_state(state);
        let status = async |req: Request<Body>| app.clone().oneshot(req).await.unwrap().status();
        let request = |body| sync_request(&token, &item, Some(body));
        let invalid = app.clone().oneshot(request(json!({}))).await.unwrap();
        assert_json_rejection(invalid).await;
        let domain = app
            .clone()
            .oneshot(request(json!({
                "intent":"reset","mutation_id":"invalid","base_revision":0
            })))
            .await
            .unwrap();
        assert_eq!(domain.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(domain.headers()["content-type"], "application/json");
        assert!(body_json(domain).await["code"].is_string());
        let update = json!({"base_revision":0,"mutation_id":PlaybackMutationId::new().to_string(),
            "intent":"progress","position_seconds":20,"duration_seconds":100.0});
        for (field, invalid) in [
            ("base_revision", json!(-1)),
            ("mutation_id", json!("bad")),
            ("intent", json!("reset")),
            ("duration_seconds", json!(0)),
            ("position_seconds", json!(-2)),
            ("position_seconds", json!(31536001)),
            ("duration_seconds", json!(null)),
        ] {
            let mut bad = update.clone();
            bad[field] = invalid;
            assert_eq!(status(request(bad)).await, StatusCode::UNPROCESSABLE_ENTITY);
        }
        assert_eq!(
            status(request(json!({"mutation_id":"x".repeat(4096)}))).await,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        assert_eq!(
            status(sync_request(&token, &ItemId::new(), Some(update))).await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            status(sync_request("", &item, None)).await,
            StatusCode::UNAUTHORIZED
        );
        let response = app
            .oneshot(sync_request(&token, &item, None))
            .await
            .unwrap();
        assert_eq!(body_json(response).await["revision"], 0);
    }

    #[tokio::test]
    async fn update_position_then_get_state_and_continue_watching() {
        let (state, token, _db) = authenticated_test_state().await;
        let item = seed_item(&_db.handle, "movie_a").await;
        let item_id = item;
        let app = router().with_state(state);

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

        // Three in-progress items with distinct positions — each must pair with its own
        // state, never a neighbor's.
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
    async fn previous_episode_requires_a_session() {
        let (state, _, _db) = authenticated_test_state().await;
        let res = router()
            .with_state(state)
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/any/previous-episode")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(body_json(res).await["code"], "unauthorized");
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

        let ep1 = mariner_core::test_support::seed_media_item_with(
            &_db.handle,
            &lib.id,
            "/tv/serial/s01e01.mkv",
            mariner_core::test_support::SeedMediaItemOptions {
                size: 1_000,
                mtime: t,
                season_id: Some(season.id.clone()),
                episode_number: Some(1),
                ..Default::default()
            },
        )
        .await;
        let ep2 = mariner_core::test_support::seed_media_item_with(
            &_db.handle,
            &lib.id,
            "/tv/serial/s01e02.mkv",
            mariner_core::test_support::SeedMediaItemOptions {
                size: 1_000,
                mtime: t,
                season_id: Some(season.id),
                episode_number: Some(2),
                ..Default::default()
            },
        )
        .await;
        let app = router().with_state(state);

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

        for (anchor, status) in [(&ep2.id, StatusCode::OK), (&ep1.id, StatusCode::NO_CONTENT)] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/v1/items/{anchor}/previous-episode"))
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), status);
            if status == StatusCode::OK {
                assert_eq!(body_json(res).await["id"], ep1.id.to_string());
            }
        }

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
