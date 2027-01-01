//! Technical-info endpoint: an item's probed container/codec data plus audio and
//! subtitle tracks. Populated by the enrichment probe phase; absent (not yet
//! probed) is a normal state, not an error.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::TechnicalInfoResponse;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::ItemId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{ProbeService, TechnicalInfoService};

// Only referenced by the `#[utoipa::path]` macro, not by Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the item technical-info resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/items/:id/technical-info", get(get_technical_info))
}

/// Get the item's technical data and probe verdict; pending/failed returns 200
/// with no summary and a `probe_state` reason.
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
    State(service): State<TechnicalInfoService>,
    State(probe): State<Option<ProbeService>>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<TechnicalInfoResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let item_id = ItemId::parse_str(&id)?;
    let detail = service
        .get_technical_info_or_request_probe(
            item_id,
            restriction.as_ref(),
            Some(auth.id()),
            auth.is_admin(),
            probe.as_ref(),
        )
        .await?;
    let mut response = TechnicalInfoResponse::from_detail(&detail, auth.is_admin())
        .with_hdr_output(
            service.hdr_output_available(),
            service.hdr_output_codec().map(str::to_owned),
        );
    response.hls_audio_selection = true;
    response.preferred_audio_index = service
        .preferred_audio(auth.profile.id, &detail.audio_tracks)
        .await?;
    Ok(Json(response))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use crate::test_helpers::standard_user_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::LibraryType;
    use mariner_core::technical_info;
    use mariner_core::test_support::now_secs;
    use mariner_core::{self, NewMediaItem};
    use mariner_core::{ProbedAudioTrack, ProbedSubtitleTrack, ProbedTechnicalInfo};
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn returns_probed_technical_info() {
        let (state, token, _db) = authenticated_test_state().await;

        let t = now_secs();
        let lib =
            mariner_core::test_support::seed_library(&_db.handle, "Movies", LibraryType::Movie, "")
                .await;
        let item = mariner_core::models::media_item::insert(
            &_db.handle,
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
            &_db.pool,
            &_db.handle,
            item.id.clone(),
            &ProbedTechnicalInfo {
                container: Some("matroska".to_owned()),
                video_codec: Some("h264".to_owned()),
                audio_codec: Some("aac".to_owned()),
                video_profile: Some("High".to_owned()),
                video_pix_fmt: Some("yuv420p".to_owned()),
                color_transfer: Some("bt709".to_owned()),
                color_primaries: Some("bt709".to_owned()),
                color_space: None,
                color_range: None,
                mastering_display: None,
                max_content_light_level: None,
                max_frame_average_light_level: None,
                dolby_vision_profile: None,
                dolby_vision_level: None,
                audio_channels: Some(6),
                audio_sample_rate: Some(48000),
                resolution_width: Some(1920),
                resolution_height: Some(1080),
                video_frame_rate: None,
                duration_seconds: Some(8888.0),
                audio_tracks: vec![
                    ProbedAudioTrack {
                        track_index: 1,
                        codec: Some("aac".to_owned()),
                        language: Some("eng".to_owned()),
                        channels: Some(6),
                        title: Some("Director commentary".into()),
                        is_default: true,
                        commentary: true,
                        ..Default::default()
                    },
                    ProbedAudioTrack {
                        track_index: 2,
                        codec: Some("aac".to_owned()),
                        language: Some("fra".to_owned()),
                        channels: Some(2),
                        ..Default::default()
                    },
                ],
                subtitle_tracks: vec![ProbedSubtitleTrack {
                    track_index: 1,
                    codec: Some("subrip".to_owned()),
                    language: Some("eng".to_owned()),
                    ..Default::default()
                }],
                chapters: vec![],
            },
        )
        .await
        .expect("store probe result");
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
        assert_eq!(body["probe_state"], "ok");
        assert_eq!(body["probe_attempts"], 0);
        assert_eq!(body["summary"]["container"], "matroska");
        assert_eq!(body["summary"]["video_codec"], "h264");
        assert_eq!(body["summary"]["video_profile"], "High");
        assert_eq!(body["summary"]["video_pix_fmt"], "yuv420p");
        assert_eq!(body["summary"]["audio_channels"], 6);
        assert_eq!(body["summary"]["resolution_width"], 1920);
        assert_eq!(body["audio_tracks"].as_array().unwrap().len(), 2);
        assert_eq!(body["audio_tracks"][0]["language"], "eng");
        assert_eq!(body["audio_tracks"][0]["title"], "Director commentary");
        assert_eq!(body["audio_tracks"][0]["commentary"], true);
        assert_eq!(body["preferred_audio_index"], 2);
        assert_eq!(body["hls_audio_selection"], true);
        assert_eq!(body["subtitle_tracks"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn returns_pending_verdict_when_not_probed() {
        let (state, token, _db) = authenticated_test_state().await;

        let t = now_secs();
        let lib = mariner_core::test_support::seed_library(
            &_db.handle,
            "Movies 2",
            LibraryType::Movie,
            "",
        )
        .await;
        let item = mariner_core::models::media_item::insert(
            &_db.handle,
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
        assert_eq!(body["probe_state"], "pending");
        assert_eq!(body["probe_attempts"], 0);
        assert!(body["summary"].is_null());
        assert!(body["audio_tracks"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn returns_failed_probe_verdict_with_the_error_for_an_admin() {
        let (state, token, _db) = authenticated_test_state().await;

        let t = now_secs();
        let lib = mariner_core::test_support::seed_library(
            &_db.handle,
            "Movies 3",
            LibraryType::Movie,
            "",
        )
        .await;
        let item = mariner_core::models::media_item::insert(
            &_db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path("/movies/broken.mkv".to_owned())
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
        mariner_core::models::probe_state::record_probe_failure(
            &_db.pool,
            &_db.handle,
            item.id.clone(),
            item.mtime,
            item.size,
            mariner_core::PROBE_VERSION,
            "ffprobe failed (exit status: 1): invalid data",
        )
        .await
        .expect("record probe failure");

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
        assert_eq!(body["probe_state"], "failed");
        assert_eq!(body["probe_attempts"], 1);
        assert!(body["summary"].is_null());
        assert!(
            body["probe_error"]
                .as_str()
                .is_some_and(|error| error.contains("ffprobe")),
            "admins see the probe error, got: {}",
            body["probe_error"]
        );
    }

    #[tokio::test]
    async fn hides_the_probe_error_from_a_non_admin_session() {
        let db = mariner_core::test_support::test_db().await;
        let t = now_secs();
        let lib = mariner_core::test_support::seed_library(
            &db.handle,
            "Movies viewer",
            LibraryType::Movie,
            "",
        )
        .await;
        let item = mariner_core::models::media_item::insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/movies/viewer-broken.mkv".to_owned())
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
        mariner_core::models::probe_state::record_probe_failure(
            &db.pool,
            &db.handle,
            item.id.clone(),
            item.mtime,
            item.size,
            mariner_core::PROBE_VERSION,
            "ffprobe failed (exit status: 1): invalid data",
        )
        .await
        .expect("record probe failure");

        let (state, token) = standard_user_state(&db, std::slice::from_ref(&lib.id), None).await;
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
        assert_eq!(body["probe_state"], "failed");
        assert_eq!(body["probe_attempts"], 1);
        assert!(
            body["probe_error"].is_null(),
            "non-admins must not see the path-carrying probe error"
        );
    }

    #[tokio::test]
    async fn returns_404_for_nonexistent_item() {
        let (state, token, _db) = authenticated_test_state().await;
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
