use super::{
    ApiError, AuthUser, IntoResponse, ItemId, Json, Path, PlaybackService, State, restriction,
};
use crate::error::ErrorBody;
use crate::routes::dto::{PlaybackSnapshotsResponse, PlaybackSyncResponse};
use axum::http::header;
use mariner_core::PlaybackMutationId;
use mariner_core::services::playback::{
    PlaybackRevision, ProgressSample, SnapshotBatch, SyncRequest,
};
use serde::Deserialize;
use utoipa::ToSchema;

pub fn router() -> axum::Router<crate::AppState> {
    axum::Router::new()
        .route(
            "/api/v1/playback-sync/snapshots",
            axum::routing::post(playback_snapshots),
        )
        .route(
            "/api/v1/items/:id/playback-sync",
            axum::routing::get(get_playback_sync)
                .post(launch_playback_sync)
                .put(put_playback_sync),
        )
        .layer(axum::extract::DefaultBodyLimit::max(4096))
}

#[derive(Deserialize, ToSchema)]
#[serde(tag = "intent", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlaybackSyncRequest {
    Progress {
        #[schema(format = "uuid")]
        launch_id: Option<String>,
        #[schema(format = "uuid")]
        expected_viewer: Option<String>,
        #[schema(format = "uuid")]
        mutation_id: String,
        /// Omit only on a never-recorded item.
        #[schema(minimum = 0)]
        base_revision: Option<i64>,
        #[schema(minimum = 0, maximum = 31536000)]
        position_seconds: f64,
        #[schema(exclusive_minimum = 0, maximum = 31536000)]
        duration_seconds: f64,
    },
    Replay {
        #[schema(format = "uuid")]
        launch_id: Option<String>,
        #[schema(format = "uuid")]
        expected_viewer: Option<String>,
        #[schema(format = "uuid")]
        mutation_id: String,
        #[schema(minimum = 0)]
        base_revision: i64,
        #[schema(minimum = 0, maximum = 31536000)]
        position_seconds: f64,
        #[schema(exclusive_minimum = 0, maximum = 31536000)]
        duration_seconds: f64,
    },
    Watched {
        #[schema(format = "uuid")]
        expected_viewer: Option<String>,
        #[schema(format = "uuid")]
        mutation_id: String,
        #[schema(minimum = 0)]
        base_revision: i64,
    },
    Reset {
        #[schema(format = "uuid")]
        expected_viewer: Option<String>,
        #[schema(format = "uuid")]
        mutation_id: String,
        #[schema(minimum = 0)]
        base_revision: i64,
    },
}

impl TryFrom<PlaybackSyncRequest> for SyncRequest {
    type Error = ApiError;
    fn try_from(body: PlaybackSyncRequest) -> Result<Self, Self::Error> {
        let manual = |mutation: &str,
                      revision,
                      build: fn(PlaybackMutationId, PlaybackRevision) -> SyncRequest|
         -> Result<_, ApiError> {
            Ok(build(
                PlaybackMutationId::parse_str(mutation)?,
                PlaybackRevision::new(revision)?,
            ))
        };
        Ok(match body {
            PlaybackSyncRequest::Progress {
                launch_id,
                mutation_id,
                base_revision,
                position_seconds,
                duration_seconds,
                ..
            } => SyncRequest::Progress(
                PlaybackMutationId::parse_str(&mutation_id)?,
                base_revision.map(PlaybackRevision::new).transpose()?,
                ProgressSample::new(position_seconds, duration_seconds)?.with_launch(
                    launch_id
                        .as_deref()
                        .map(mariner_core::PlaybackLaunchId::parse_str)
                        .transpose()?,
                ),
            ),
            PlaybackSyncRequest::Replay {
                launch_id,
                mutation_id,
                base_revision,
                position_seconds,
                duration_seconds,
                ..
            } => SyncRequest::Replay(
                PlaybackMutationId::parse_str(&mutation_id)?,
                PlaybackRevision::new(base_revision)?,
                ProgressSample::new(position_seconds, duration_seconds)?.with_launch(
                    launch_id
                        .as_deref()
                        .map(mariner_core::PlaybackLaunchId::parse_str)
                        .transpose()?,
                ),
            ),
            PlaybackSyncRequest::Watched {
                mutation_id,
                base_revision,
                ..
            } => manual(&mutation_id, base_revision, SyncRequest::Watched)?,
            PlaybackSyncRequest::Reset {
                mutation_id,
                base_revision,
                ..
            } => manual(&mutation_id, base_revision, SyncRequest::Reset)?,
        })
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaybackSnapshotsRequest {
    /// Distinct media UUIDs; alternate spellings of the same UUID count as duplicates.
    #[schema(min_items = 1, max_items = 50)]
    pub item_ids: Vec<String>,
}

/// Read a single consistent snapshot in request order. Null snapshot means missing or
/// inaccessible; only a non-null snapshot with null state indicates absent history.
#[utoipa::path(
    post, path = "/api/v1/playback-sync/snapshots", request_body = PlaybackSnapshotsRequest,
    responses(
        (status = 200, description = "Ordered viewer snapshots", body = PlaybackSnapshotsResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 413, description = "Body exceeds 4096 bytes", body = String, content_type = "text/plain"),
        (status = 400, description = "Malformed JSON", body = String, content_type = "text/plain"),
        (status = 415, description = "Expected JSON content type", body = String, content_type = "text/plain"),
        (status = 422, description = "Expected 1..50 distinct media UUIDs; invalid JSON field types return plain text",
            content((ErrorBody = "application/json"), (String = "text/plain"))),
    ), tag = "playback"
)]
pub async fn playback_snapshots(
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Json(body): Json<PlaybackSnapshotsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let batch = SnapshotBatch::new(
        body.item_ids
            .iter()
            .map(|id| ItemId::parse_str(id))
            .collect::<Result<_, _>>()?,
    )?;
    let rows = playback
        .snapshots(
            auth.id(),
            batch,
            auth.is_admin(),
            restriction(&auth).as_ref(),
        )
        .await?;
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(PlaybackSnapshotsResponse::from_snapshots(rows, &auth.id())),
    ))
}

/// Discover playback sync by reading an accessible item: version 1, outcome `current`.
/// Missing progress returns a null state, not a 404. Treat unsupported versions as read-only.
#[utoipa::path(
    get, path = "/api/v1/items/{id}/playback-sync",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Viewer snapshot", body = PlaybackSyncResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 404, description = "Missing or inaccessible item", body = ErrorBody),
        (status = 422, description = "Invalid item id", body = ErrorBody),
    ), tag = "playback"
)]
pub async fn get_playback_sync(
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    reconcile(playback, auth, id, None).await
}

/// Register one intentional online playback start and return the current snapshot.
/// This does not claim progress. Echo launch_id with each eligible save. A newer
/// start may overtake older online progress on its first save. Never register
/// again for reconnects, transport retries or offline uploads. A superseded
/// player continues locally and stops writing on conflict.
#[utoipa::path(
    post, path = "/api/v1/items/{id}/playback-sync",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Ordered launch and viewer snapshot", body = PlaybackSyncResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 404, description = "Missing or inaccessible item", body = ErrorBody),
        (status = 422, description = "Invalid item id", body = ErrorBody),
    ), tag = "playback"
)]
pub async fn launch_playback_sync(
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let (launch, sync) = playback
        .launch(
            &auth.id(),
            &ItemId::parse_str(&id)?,
            auth.is_admin(),
            restriction(&auth).as_ref(),
        )
        .await?;
    let mut response = PlaybackSyncResponse::from_sync(&sync, &auth.id());
    response.launch_id = Some(launch.to_string());
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(response),
    ))
}

/// Save against the observed revision. Progress cannot undo completion: use replay
/// against a known completion. Explicit reset clears current progress and completion,
/// returning null state while retaining lifetime plays, watch statistics and revision. Never
/// reset on ordinary restart or download removal. Use a fresh mutation UUID per
/// immutable request and retry with exactly the same payload. Probed duration wins;
/// profile save and completion thresholds apply when received (defaults 5% and 95%).
/// Use watched for present movie and TV library files, including standalone extras, and reset for unwatched.
/// Both require the current revision and supersede earlier playback starts.
/// Watched credits one transition, with zero seconds if duration is unknown.
/// An identical last accepted mutation
/// returns duplicate; stale or unsafe writes return conflict. Consume the returned
/// snapshot, never rebase an obsolete mutation. Ordering ignores device clocks.
/// For every intent, send expected_viewer from discovery to fence account changes.
/// Omission or null is supported for compatibility: the write is scoped solely
/// to the currently authenticated account, with no account-change protection.
#[utoipa::path(
    put, path = "/api/v1/items/{id}/playback-sync",
    params(("id" = String, Path, description = "Media item id")),
    request_body = PlaybackSyncRequest,
    responses(
        (status = 200, description = "Applied, duplicate, conflict or below_floor", body = PlaybackSyncResponse),
        (status = 409, description = "expected_viewer differs from authenticated account. Discard this session; do not retry.", body = ErrorBody),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 404, description = "Missing or inaccessible item", body = ErrorBody),
        (status = 413, description = "Body exceeds 4096 bytes", body = String, content_type = "text/plain"),
        (status = 400, description = "Malformed JSON", body = String, content_type = "text/plain"),
        (status = 415, description = "Expected JSON content type", body = String, content_type = "text/plain"),
        (status = 422, description = "Invalid id, mutation or seconds; invalid JSON field types return plain text",
            content((ErrorBody = "application/json"), (String = "text/plain"))),
    ), tag = "playback"
)]
pub async fn put_playback_sync(
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<PlaybackSyncRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let expected = match &body {
        PlaybackSyncRequest::Progress {
            expected_viewer, ..
        }
        | PlaybackSyncRequest::Replay {
            expected_viewer, ..
        }
        | PlaybackSyncRequest::Watched {
            expected_viewer, ..
        }
        | PlaybackSyncRequest::Reset {
            expected_viewer, ..
        } => expected_viewer,
    };
    if let Some(viewer) = expected
        && mariner_core::UserId::parse_str(viewer)? != auth.id()
    {
        return Err(ApiError::Conflict("playback viewer changed".into()));
    }
    reconcile(playback, auth, id, Some(body.try_into()?)).await
}

async fn reconcile(
    playback: PlaybackService,
    auth: AuthUser,
    id: String,
    request: Option<SyncRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let sync = playback
        .reconcile(
            auth.id(),
            ItemId::parse_str(&id)?,
            auth.is_admin(),
            restriction(&auth).as_ref(),
            request,
        )
        .await?;
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(PlaybackSyncResponse::from_sync(&sync, &auth.id())),
    ))
}
