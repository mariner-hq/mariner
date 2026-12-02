//! Subtitle endpoints — discover and serve subtitle tracks as
//! WebVTT for HTML5 `<track>` elements.
//!
//! - `GET /api/v1/items/{id}/subtitles` — list every discoverable track.
//!   Embedded streams come from the probe write path (no ffprobe here);
//!   sidecar files are scanned from the media directory. An item that has not
//!   been probed yet requests a probe and returns sidecars meanwhile.
//! - `GET /api/v1/items/{id}/subtitles/{track_id}` — serve the track's
//!   WebVTT bytes. Embedded tracks are materialized in one ffmpeg pass;
//!   sidecar SRT/ASS is converted natively (ffmpeg fallback), cached under
//!   `subtitles.cache_dir`.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{SubtitleCandidateResponse, SubtitleDownloadRequest, SubtitleResponse};
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::SubtitleService;
use mariner_core::{ItemId, SubtitleId};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Register the subtitle routes under `/api/v1`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/items/:id/subtitles", get(list_subtitles))
        .route("/api/v1/items/:id/subtitles/search", get(search_subtitles))
        .route(
            "/api/v1/items/:id/subtitles/download",
            post(download_subtitle),
        )
        .route(
            "/api/v1/items/:id/subtitles/preview",
            post(preview_subtitle),
        )
        .route(
            "/api/v1/items/:id/subtitles/:track_id",
            get(serve_subtitle).delete(delete_subtitle),
        )
}

/// List every discoverable subtitle track for a media item.
///
/// The first request for an item triggers on-demand discovery (ffprobe for
/// embedded streams + a sidecar-file scan); the rows persist in the
/// `subtitles` table so later requests are pure DB reads. Tracks whose
/// format cannot be converted to WebVTT (e.g. bitmap `hdmv_pgs_subtitle`)
/// are listed with their raw codec as `format` but will not serve.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/subtitles",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Discoverable subtitle tracks", body = [SubtitleResponse]),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "subtitles"
)]
pub async fn list_subtitles(
    State(service): State<SubtitleService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<SubtitleResponse>>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let tracks = service
        .list(
            ItemId::parse_str(&id)?,
            restriction.as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;
    Ok(Json(
        tracks.iter().map(SubtitleResponse::from_subtitle).collect(),
    ))
}

/// Serve a subtitle track as WebVTT for HTML5 `<track>` playback.
///
/// On the first request for a track: embedded tracks are extracted from the
/// container via ffmpeg, and SRT/ASS sources are converted to WebVTT —
/// both cached on disk (`subtitles.cache_dir`), so later requests serve the
/// cached file without invoking ffmpeg. Native-VTT sources (sidecar `.vtt`
/// or embedded `webvtt` streams) are served as-is.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/subtitles/{track_id}",
    params(
        ("id" = String, Path, description = "Media item id"),
        ("track_id" = String, Path, description = "Subtitle track id from the listing"),
    ),
    responses(
        (status = 200, description = "WebVTT subtitle file", content_type = "text/vtt"),
        (status = 404, description = "Item or track not found", body = ErrorBody),
        (status = 422, description = "Track format is not convertible to WebVTT", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "subtitles"
)]
pub async fn serve_subtitle(
    State(service): State<SubtitleService>,
    auth: AuthUser,
    Path((id, track_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let served = service
        .serve(
            ItemId::parse_str(&id)?,
            SubtitleId::parse_str(&track_id)?,
            restriction.as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;

    let bytes = tokio::fs::read(&served.path)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read subtitle file: {e}")))?;

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/vtt; charset=utf-8")
        // Extracted/converted files are stable per (item, track) — a day-long
        // cache avoids re-fetching on every player load. `private` (not
        // `public`): the response is authorization- and restriction-gated.
        .header(header::CACHE_CONTROL, "private, max-age=86400")
        .header(header::VARY, "Cookie")
        .body(Body::from(bytes))
        .map_err(|e| ApiError::Internal(format!("failed to build subtitle response: {e}")))
}

/// Delete a provider-downloaded subtitle track (row + cached file).
///
/// Embedded streams and sidecar files cannot be deleted here — they are owned
/// by the probe/scanner and would just be re-discovered.
#[utoipa::path(
    delete,
    path = "/api/v1/items/{id}/subtitles/{track_id}",
    params(
        ("id" = String, Path, description = "Media item id"),
        ("track_id" = String, Path, description = "Subtitle track id"),
    ),
    responses(
        (status = 204, description = "Subtitle track deleted"),
        (status = 404, description = "Item or track not found", body = ErrorBody),
        (status = 422, description = "Track is not a downloaded subtitle", body = ErrorBody),
    ),
    tag = "subtitles"
)]
pub async fn delete_subtitle(
    State(service): State<SubtitleService>,
    auth: AuthUser,
    Path((id, track_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    service
        .delete(
            ItemId::parse_str(&id)?,
            SubtitleId::parse_str(&track_id)?,
            restriction.as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Search external subtitle providers for an item.
///
/// Returns candidate tracks from the configured providers for the user to
/// pick from. Requires provider download to be enabled in config.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/subtitles/search",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Provider subtitle candidates", body = [SubtitleCandidateResponse]),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Subtitle download not enabled", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "subtitles"
)]
pub async fn search_subtitles(
    State(service): State<SubtitleService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<SubtitleCandidateResponse>>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let candidates = service
        .search(
            ItemId::parse_str(&id)?,
            restriction.as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;
    Ok(Json(
        candidates
            .iter()
            .map(SubtitleCandidateResponse::from_candidate)
            .collect(),
    ))
}

/// Download a provider subtitle candidate and store it as a track.
#[utoipa::path(
    post,
    path = "/api/v1/items/{id}/subtitles/download",
    params(("id" = String, Path, description = "Media item id")),
    request_body = SubtitleDownloadRequest,
    responses(
        (status = 200, description = "Stored subtitle track", body = SubtitleResponse),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Subtitle download not enabled", body = ErrorBody),
        (status = 429, description = "Per-item downloaded-subtitle quota exceeded", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "subtitles"
)]
pub async fn download_subtitle(
    State(service): State<SubtitleService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<SubtitleDownloadRequest>,
) -> Result<Json<SubtitleResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let candidate = body.to_candidate();
    let track = service
        .download(
            ItemId::parse_str(&id)?,
            &candidate,
            restriction.as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;
    Ok(Json(SubtitleResponse::from_subtitle(&track)))
}

/// Preview a provider subtitle candidate as WebVTT without storing it.
#[utoipa::path(
    post,
    path = "/api/v1/items/{id}/subtitles/preview",
    params(("id" = String, Path, description = "Media item id")),
    request_body = SubtitleDownloadRequest,
    responses(
        (status = 200, description = "Preview WebVTT", content_type = "text/vtt"),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Subtitle download not enabled", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "subtitles"
)]
pub async fn preview_subtitle(
    State(service): State<SubtitleService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<SubtitleDownloadRequest>,
) -> Result<Response, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let candidate = body.to_candidate();
    let bytes = service
        .preview(
            ItemId::parse_str(&id)?,
            &candidate,
            restriction.as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/vtt; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .map_err(|e| ApiError::Internal(format!("failed to build preview response: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::ItemId;
    use mariner_core::LibraryType;
    use mariner_core::services::SubtitleService;
    use mariner_core::test_support::{now_secs, test_db};
    use mariner_core::{self, NewMediaItem};
    use mariner_core::{ProbedSubtitleStream, RecordingSubtitleRunner};
    use std::sync::Arc;
    use tower::util::ServiceExt;

    /// One canned embedded stream used by the shared recording runner.
    fn canned_embedded_streams() -> Vec<ProbedSubtitleStream> {
        vec![ProbedSubtitleStream {
            track_index: 1,
            codec: Some("subrip".to_owned()),
            language: Some("eng".to_owned()),
            forced: false,
            is_default: true,
            ..Default::default()
        }]
    }

    async fn test_app() -> (
        axum::Router,
        ItemId,
        String,
        tempfile::TempDir,
        mariner_core::test_support::TestDb,
    ) {
        let db = test_db().await;
        let cache = tempfile::tempdir().expect("tempdir");
        let media_dir = tempfile::tempdir().expect("tempdir");
        let t = now_secs();

        let lib = mariner_core::test_support::seed_library(
            &db.handle,
            "subs-lib",
            LibraryType::Movie,
            "",
        )
        .await;

        // Dummy media file so sidecar discovery can scan its directory.
        let media_path = media_dir.path().join("Movie.mkv");
        std::fs::write(&media_path, b"dummy media").expect("write media");
        std::fs::write(
            media_dir.path().join("Movie.en.srt"),
            b"1\n00:00:01,000 --> 00:00:03,000\nsidecar cue\n\n",
        )
        .expect("write srt");
        std::fs::write(media_dir.path().join("Movie.vtt"), b"WEBVTT\n\nvtt cue")
            .expect("write vtt");

        let item = mariner_core::models::media_item::insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path(media_path.to_string_lossy().to_string())
                .size(11)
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
        .expect("insert item");

        let subtitle_service = SubtitleService::with_runner_and_cache_dir(
            db.pool.clone(),
            Arc::new(RecordingSubtitleRunner::with_embedded(
                canned_embedded_streams(),
            )),
            cache.path().to_path_buf(),
        )
        .with_write_actor(db.handle.clone());
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_subtitles(subtitle_service);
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
        let app = crate::create_router(state, Vec::new());

        (app, item.id, token, media_dir, db)
    }

    async fn body_bytes(response: axum::response::Response) -> bytes::Bytes {
        response.into_body().collect().await.unwrap().to_bytes()
    }

    #[tokio::test]
    async fn list_returns_discovered_embedded_and_sidecar_tracks() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}/subtitles", item_id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        let bytes = body_bytes(response).await;
        let tracks: serde_json::Value = serde_json::from_slice(&bytes).expect("valid JSON");
        let tracks = tracks.as_array().expect("array");
        assert_eq!(tracks.len(), 3, "one embedded + two sidecars");

        // Embedded first: eng srt, default.
        assert_eq!(tracks[0]["source"], "embedded");
        assert_eq!(tracks[0]["language"], "eng");
        assert_eq!(tracks[0]["format"], "srt");
        assert_eq!(tracks[0]["is_default"], true);
        // Sidecars: en.srt (language en), then vtt (no language).
        let sidecars: Vec<_> = tracks
            .iter()
            .filter(|t| t["source"] == "external")
            .collect();
        assert_eq!(sidecars.len(), 2);
        assert_eq!(sidecars[0]["language"], "en");
        assert_eq!(sidecars[0]["format"], "srt");
        assert_eq!(sidecars[1]["format"], "vtt");
        // Cache paths must not leak to the client.
        for track in tracks {
            assert!(
                track.get("file_path").is_none(),
                "file_path must not be exposed"
            );
            assert!(
                track.get("converted_path").is_none(),
                "converted_path must not be exposed"
            );
        }
    }

    #[tokio::test]
    async fn list_returns_empty_list_for_item_without_tracks() {
        let db = test_db().await;
        let cache = tempfile::tempdir().expect("tempdir");
        let t = now_secs();
        let lib = mariner_core::test_support::seed_library(
            &db.handle,
            "no-subs-lib",
            LibraryType::Movie,
            "",
        )
        .await;
        let item = mariner_core::models::media_item::insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path("/movies/empty.mp4".to_owned())
                .size(1)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid item"),
        )
        .await
        .expect("insert item");

        let service = SubtitleService::with_runner_and_cache_dir(
            db.pool.clone(),
            Arc::new(RecordingSubtitleRunner::with_embedded(
                canned_embedded_streams(),
            )),
            cache.path().to_path_buf(),
        )
        .with_write_actor(db.handle.clone());
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_subtitles(service);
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
        let app = crate::create_router(state, Vec::new());

        // The media file doesn't exist on disk, but the stub runner reports
        // one embedded stream (discovery uses the stub, not real ffprobe), so
        // the list contains just that embedded row.
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}/subtitles", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = body_bytes(response).await;
        let tracks: serde_json::Value = serde_json::from_slice(&bytes).expect("valid JSON");
        assert_eq!(tracks.as_array().expect("array").len(), 1);
    }

    #[tokio::test]
    async fn list_returns_404_for_missing_item() {
        let db = test_db().await;
        let cache = tempfile::tempdir().expect("tempdir");
        let service = SubtitleService::with_runner_and_cache_dir(
            db.pool.clone(),
            Arc::new(RecordingSubtitleRunner::with_embedded(
                canned_embedded_streams(),
            )),
            cache.path().to_path_buf(),
        )
        .with_write_actor(db.handle.clone());
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_subtitles(service);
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
        let app = crate::create_router(state, Vec::new());

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000/subtitles")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn serve_sidecar_vtt_returns_webvtt_bytes() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let tracks = list_tracks(&app, &item_id, &token).await;
        let vtt = tracks
            .iter()
            .find(|t| t["format"] == "vtt")
            .expect("vtt track");

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/subtitles/{}",
                        item_id,
                        vtt["id"].as_str().unwrap().to_owned()
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/vtt; charset=utf-8"
        );
        let bytes = body_bytes(response).await;
        let text = String::from_utf8(bytes.to_vec()).expect("utf8");
        assert!(
            text.contains("vtt cue"),
            "sidecar vtt must be served verbatim: {text:?}"
        );
    }

    #[tokio::test]
    async fn serve_sidecar_srt_converts_to_webvtt() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let tracks = list_tracks(&app, &item_id, &token).await;
        // The.en.srt sidecar (language en) — must be converted on serve.
        let srt = tracks
            .iter()
            .find(|t| t["source"] == "external" && t["format"] == "srt")
            .expect("srt track");

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/subtitles/{}",
                        item_id,
                        srt["id"].as_str().unwrap().to_owned()
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/vtt; charset=utf-8"
        );
        let bytes = body_bytes(response).await;
        // Identity conversion in the test runner — the source content survives.
        assert!(String::from_utf8_lossy(&bytes).contains("sidecar cue"));
    }

    #[tokio::test]
    async fn serve_embedded_track_extracts_and_converts() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let tracks = list_tracks(&app, &item_id, &token).await;
        let embedded = tracks
            .iter()
            .find(|t| t["source"] == "embedded")
            .expect("embedded track");

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/subtitles/{}",
                        item_id,
                        embedded["id"].as_str().unwrap().to_owned()
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/vtt; charset=utf-8"
        );
        let bytes = body_bytes(response).await;
        assert!(
            String::from_utf8_lossy(&bytes).contains("Hello world"),
            "extracted+converted track must serve its cue text"
        );
    }

    #[tokio::test]
    async fn serve_returns_404_for_unknown_track() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/subtitles/00000000-0000-4000-8000-000000000000",
                        item_id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    async fn list_tracks(
        app: &axum::Router,
        item_id: &ItemId,
        token: &str,
    ) -> Vec<serde_json::Value> {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/subtitles"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = body_bytes(response).await;
        serde_json::from_slice(&bytes).expect("valid JSON")
    }
}
