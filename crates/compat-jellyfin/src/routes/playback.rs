//! Playback routes: playback info, progress reporting, and direct-play bytes.
//!
//! The playback decision (direct play / remux / transcode) lives in the core
//! playback-serving layer. This 0.1 adapter exposes the direct-play leg —
//! the URL shape a Jellyfin client already understands:
//!
//! ```text
//! GET /Videos/{itemId}/stream?static=true&mediaSourceId={itemId}
//! ```
//!
//! Remux and HLS remain available only through the native Mariner endpoints;
//! the adapter reports them as unsupported in `PlaybackInfo` rather than
//! advertising a URL it cannot serve. See the README.

use crate::auth::AuthenticatedUser;
use crate::dto::{MediaSourceInfo, PlaybackInfoResponse, PlaybackProgressInfo};
use crate::error::AdapterError;
use crate::mapping::{
    container_from_path, item_name, media_streams, seconds_from_ticks, ticks_from_seconds,
};
use crate::state::JellyfinState;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use mariner_core::services::{
    ByteRange, ParseRangeResult, PlaybackSessionOptions, PositionUpdate, StreamService,
};
use mariner_core::ItemId;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

pub(crate) fn router() -> Router<JellyfinState> {
    Router::new()
        .route(
            "/Items/:item_id/PlaybackInfo",
            get(playback_info).post(playback_info),
        )
        .route("/Sessions/Playing/Progress", post(report_progress))
        .route(
            "/Videos/:item_id/stream",
            get(stream_direct).head(stream_direct),
        )
}

async fn playback_info(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<PlaybackInfoResponse>, AdapterError> {
    let item_id = ItemId::parse_str(&id)
        .map_err(|_| AdapterError::BadRequest("invalid item id".to_owned()))?;
    let restriction = auth.restriction();
    let enriched = state
        .items
        .get_item(
            item_id.clone(),
            restriction.as_ref(),
            Some(auth.id()),
            auth.is_admin(),
        )
        .await?;
    let technical = state
        .technical
        .get_technical_info(
            item_id.clone(),
            restriction.as_ref(),
            Some(auth.id()),
            auth.is_admin(),
        )
        .await?;

    let container = technical
        .as_ref()
        .and_then(|info| info.summary.container.as_deref())
        .and_then(|container| container.split(',').next())
        .filter(|token| !token.trim().is_empty())
        .map(|token| token.trim().to_owned())
        .or_else(|| container_from_path(&enriched.item.path));
    let duration_seconds = technical
        .as_ref()
        .and_then(|info| info.summary.duration_seconds)
        .filter(|seconds| *seconds > 0.0)
        .or_else(|| {
            enriched
                .metadata
                .as_ref()
                .and_then(|meta| meta.runtime)
                .map(|minutes| minutes as f64 * 60.0)
        });
    let streams = technical
        .as_ref()
        .map(media_streams)
        .filter(|streams| !streams.is_empty());

    let source = MediaSourceInfo {
        protocol: "File".to_owned(),
        id: item_id.to_string(),
        name: Some(item_name(
            &enriched.item,
            enriched.metadata.as_ref().map(|meta| meta.title.as_str()),
        )),
        source_type: "Default".to_owned(),
        container,
        size: Some(enriched.item.size),
        run_time_ticks: duration_seconds.map(ticks_from_seconds),
        // 0.1 serves the source file directly; remux/transcode are native-only.
        supports_direct_play: true,
        supports_direct_stream: false,
        supports_transcoding: false,
        media_streams: streams,
    };

    Ok(Json(PlaybackInfoResponse {
        media_sources: vec![source],
        play_session_id: Some(uuid::Uuid::new_v4().to_string()),
    }))
}

async fn report_progress(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Json(body): Json<PlaybackProgressInfo>,
) -> Result<StatusCode, AdapterError> {
    let raw_id = body
        .item_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| AdapterError::BadRequest("ItemId is required".to_owned()))?;
    let item_id = ItemId::parse_str(raw_id)
        .map_err(|_| AdapterError::BadRequest("invalid item id".to_owned()))?;
    let position_ticks = body.position_ticks.unwrap_or(0);
    if position_ticks < 0 {
        return Err(AdapterError::Unprocessable(
            "PositionTicks must be non-negative".to_owned(),
        ));
    }
    let position_seconds = seconds_from_ticks(position_ticks);

    let restriction = auth.restriction();
    // The probed duration is authoritative. When the item has not been probed,
    // fall back to the duration recorded by an existing playback row; without
    // any duration the 5%/95% thresholds cannot be applied, so the report is
    // acknowledged and dropped (Jellyfin sends progress every few seconds).
    let technical = state
        .technical
        .get_technical_info(
            item_id.clone(),
            restriction.as_ref(),
            Some(auth.id()),
            auth.is_admin(),
        )
        .await?;
    let probed_duration = technical
        .as_ref()
        .and_then(|info| info.summary.duration_seconds)
        .filter(|seconds| *seconds > 0.0);
    let duration_seconds = match probed_duration {
        Some(duration) => duration,
        None => {
            // Unprobed: the stored metadata runtime is the next-best duration
            // (the same value PlaybackInfo reports). Only when neither exists
            // is the report dropped.
            let metadata_duration = state
                .items
                .get_item(
                    item_id.clone(),
                    restriction.as_ref(),
                    Some(auth.id()),
                    auth.is_admin(),
                )
                .await?
                .metadata
                .as_ref()
                .and_then(|meta| meta.runtime)
                .map(|minutes| minutes as f64 * 60.0)
                .filter(|duration| *duration > 0.0);
            match metadata_duration {
                Some(duration) => duration,
                None => state
                    .playback
                    .get_state(
                        auth.id(),
                        item_id.clone(),
                        auth.is_admin(),
                        restriction.as_ref(),
                    )
                    .await?
                    .map(|state| state.duration_seconds)
                    .filter(|duration| *duration > 0.0)
                    .unwrap_or(0.0),
            }
        }
    };
    if duration_seconds <= 0.0 {
        return Ok(StatusCode::NO_CONTENT);
    }

    match state
        .playback
        .update_position(
            auth.id(),
            item_id,
            position_seconds,
            duration_seconds,
            auth.is_admin(),
            restriction.as_ref(),
        )
        .await?
    {
        PositionUpdate::BelowFloor | PositionUpdate::Saved(_) => Ok(StatusCode::NO_CONTENT),
    }
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct StreamQuery {
    #[serde(default, rename = "startTimeTicks", alias = "StartTimeTicks")]
    start_time_ticks: Option<i64>,
}

async fn stream_direct(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Path(id): Path<String>,
    method: Method,
    headers: HeaderMap,
    Query(query): Query<StreamQuery>,
) -> Result<Response, AdapterError> {
    let item_id = ItemId::parse_str(&id)
        .map_err(|_| AdapterError::BadRequest("invalid item id".to_owned()))?;
    let restriction = auth.restriction();
    let user_id = auth.id();

    let metadata = state
        .stream
        .resolve_metadata(
            item_id.clone(),
            restriction.as_ref(),
            Some((&user_id, auth.is_admin())),
        )
        .await?;

    let file_metadata =
        tokio::fs::metadata(&metadata.file_path)
            .await
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => AdapterError::NotFound,
                _ => AdapterError::Internal(format!("failed to stat media file: {error}")),
            })?;
    let file_size = file_metadata.len();

    if method == Method::GET {
        let position_seconds = query
            .start_time_ticks
            .map(seconds_from_ticks)
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .unwrap_or(0.0);
        // Mint the resume row so periodic progress reports have a row to
        // update — the same contract as the native stream route.
        let _ = state
            .playback
            .start_session(
                user_id,
                item_id,
                PlaybackSessionOptions {
                    position_seconds,
                    duration_seconds: metadata.duration_seconds,
                },
                auth.is_admin(),
                restriction.as_ref(),
            )
            .await?;
    }

    let file = tokio::fs::File::open(&metadata.file_path)
        .await
        .map_err(|error| AdapterError::Internal(format!("failed to open media file: {error}")))?;

    if method == Method::HEAD {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, &metadata.content_type)
            .header(header::CONTENT_LENGTH, file_size)
            .header(header::ACCEPT_RANGES, "bytes")
            .body(Body::empty())
            .map_err(|error| AdapterError::Internal(format!("failed to build response: {error}")));
    }

    let range = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    match StreamService::parse_range(range, file_size) {
        ParseRangeResult::Partial(ByteRange { start, end }) => {
            let length = end - start + 1;
            let mut reader = tokio::io::BufReader::new(file);
            reader
                .seek(std::io::SeekFrom::Start(start))
                .await
                .map_err(|error| AdapterError::Internal(format!("failed to seek: {error}")))?;
            let stream = ReaderStream::with_capacity(reader.take(length), 64 * 1024);
            Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, &metadata.content_type)
                .header(header::CONTENT_LENGTH, length)
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{end}/{file_size}"),
                )
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::from_stream(stream))
                .map_err(|error| {
                    AdapterError::Internal(format!("failed to build response: {error}"))
                })
        }
        ParseRangeResult::Unsatisfiable => Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{file_size}"))
            .body(Body::empty())
            .map_err(|error| AdapterError::Internal(format!("failed to build response: {error}"))),
        ParseRangeResult::Full => {
            let stream = ReaderStream::with_capacity(file, 64 * 1024);
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, &metadata.content_type)
                .header(header::CONTENT_LENGTH, file_size)
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::from_stream(stream))
                .map_err(|error| {
                    AdapterError::Internal(format!("failed to build response: {error}"))
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn playback_info_reports_direct_play_and_ticks() {
        let (state, token, db) = test_support::state_with_admin().await;
        let library = test_support::seed_movie_library(&db, "Movies", "movies").await;
        let item = test_support::seed_item(
            &db,
            &library,
            "movies/Heat.1995.mkv",
            "Heat",
            Some("R"),
            170,
        )
        .await;
        let app = crate::router(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/Items/{}/PlaybackInfo", item.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        let source = &body["MediaSources"][0];
        assert_eq!(source["Id"], item.id.to_string());
        assert_eq!(source["Protocol"], "File");
        assert_eq!(source["Container"], "mkv");
        assert_eq!(source["SupportsDirectPlay"], true);
        assert_eq!(source["SupportsTranscoding"], false);
        assert_eq!(source["RunTimeTicks"], 170 * 60 * 10_000_000_i64);
    }

    #[tokio::test]
    async fn progress_updates_resume_state() {
        let (state, token, db) = test_support::state_with_admin().await;
        let library = test_support::seed_movie_library(&db, "Movies", "movies").await;
        let item = test_support::seed_item(
            &db,
            &library,
            "movies/Heat.1995.mkv",
            "Heat",
            Some("R"),
            170,
        )
        .await;
        test_support::seed_progress(&db, &item.id, 0.0, 10_200.0).await;
        let app = crate::router(state.clone());

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/Sessions/Playing/Progress")
                    .header("x-emby-token", &token)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "ItemId": item.id.to_string(),
                            "PositionTicks": 600 * 10_000_000_i64,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let saved = test_support::progress_for(&db, &item.id).await;
        assert_eq!(saved.unwrap().position_seconds, 600.0);
    }

    #[tokio::test]
    async fn direct_stream_serves_bytes_with_range() {
        let (state, token, db) = test_support::state_with_admin().await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("movie.mkv");
        std::fs::write(&path, b"0123456789").unwrap();
        let library = test_support::seed_movie_library(&db, "Movies", "movies").await;
        let item =
            test_support::seed_item(&db, &library, path.to_str().unwrap(), "Movie", None, 1).await;
        let app = crate::router(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/Videos/{}/stream?static=true", item.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], b"0123456789");

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/Videos/{}/stream?static=true", item.id))
                    .header("x-emby-token", &token)
                    .header("range", "bytes=2-5")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], b"2345");
    }
}
