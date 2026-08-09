//! Technical-info endpoint (MAR-021) — an item's probed container/codec data
//! plus audio and subtitle tracks.
//!
//! Populated by the enrichment pipeline's probe phase; absent (not yet
//! probed) is a normal state, not an error.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::TechnicalInfoResponse;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::ItemId;
use mariner_core::models::media_item;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{BrowseService, ProbeTask, ProbeWorkerPool};
use sqlx::SqlitePool;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the item technical-info resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/items/:id/technical-info", get(get_technical_info))
}

/// Get an item's probed technical data (container, codecs, resolution,
/// duration, audio/subtitle tracks).
///
/// Returns 200 with a `null`-ish body shape when the item has not been
/// probed yet: the summary fields are all `null` and track lists are empty.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/technical-info",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Probed technical data", body = TechnicalInfoResponse),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "items"
)]
pub async fn get_technical_info(
    State(service): State<BrowseService>,
    State(pool): State<SqlitePool>,
    State(probe_pool): State<Option<ProbeWorkerPool>>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<TechnicalInfoResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let item_id = ItemId::parse_str(&id)?;
    let detail = service
        .get_technical_info(item_id.clone(), restriction.as_ref())
        .await?;
    match detail {
        Some(detail) => Ok(Json(TechnicalInfoResponse::from_detail(&detail))),
        None => {
            if let Some(probe) = probe_pool {
                if let Ok(item) = media_item::find_by_id(&pool, item_id.clone()).await {
                    probe.enqueue(vec![ProbeTask {
                        library_id: item.library_id,
                        item_id: item.id,
                        path: item.path,
                        mtime: item.mtime,
                        generation: 0,
                    }]);
                }
            }
            Ok(Json(TechnicalInfoResponse {
                summary: None,
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
            }))
        }
    }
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
    use mariner_core::models::library::LibraryType;
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::technical_info;
    use mariner_core::probe::{ProbedAudioTrack, ProbedSubtitleTrack, ProbedTechnicalInfo};
    use mariner_core::test_support::{now_secs, test_pool};
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn returns_probed_technical_info() {
        let pool = test_pool().await;

        let t = now_secs();
        let lib =
            mariner_core::test_support::seed_library(&pool, "Movies", LibraryType::Movie, "").await;
        let item = media_item::insert(
            &pool,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path("/movies/example_title.mkv".to_owned())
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

        technical_info::store_probe_result(
            &pool,
            item.id.clone(),
            &ProbedTechnicalInfo {
                container: Some("matroska".to_owned()),
                video_codec: Some("h264".to_owned()),
                audio_codec: Some("aac".to_owned()),
                resolution_width: Some(1920),
                resolution_height: Some(1080),
                duration_seconds: Some(8888.0),
                audio_tracks: vec![
                    ProbedAudioTrack {
                        track_index: 1,
                        codec: Some("aac".to_owned()),
                        language: Some("eng".to_owned()),
                        channels: Some(6),
                    },
                    ProbedAudioTrack {
                        track_index: 2,
                        codec: Some("aac".to_owned()),
                        language: Some("fra".to_owned()),
                        channels: Some(2),
                    },
                ],
                subtitle_tracks: vec![ProbedSubtitleTrack {
                    track_index: 1,
                    codec: Some("subrip".to_owned()),
                    language: Some("eng".to_owned()),
                }],
            },
        )
        .await
        .expect("store probe result");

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
                    .uri(format!("/api/v1/items/{}/technical-info", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["summary"]["container"], "matroska");
        assert_eq!(body["summary"]["video_codec"], "h264");
        assert_eq!(body["summary"]["resolution_width"], 1920);
        assert_eq!(body["audio_tracks"].as_array().unwrap().len(), 2);
        assert_eq!(body["audio_tracks"][0]["language"], "eng");
        assert_eq!(body["subtitle_tracks"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn returns_null_summary_when_not_probed() {
        let pool = test_pool().await;

        let t = now_secs();
        let lib =
            mariner_core::test_support::seed_library(&pool, "Movies 2", LibraryType::Movie, "")
                .await;
        let item = media_item::insert(
            &pool,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path("/movies/unprobed.mkv".to_owned())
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
                    .uri(format!("/api/v1/items/{}/technical-info", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(body["summary"].is_null());
        assert!(body["audio_tracks"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn returns_404_for_nonexistent_item() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000/technical-info")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
