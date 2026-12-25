use super::{
    ApiError, AuthUser, IntoResponse, ItemId, Json, Path, PlaybackService, State, restriction,
};
use crate::routes::dto::PlaybackSyncResponse;
use axum::http::header;
use mariner_core::services::playback::{PlaybackIntent, SyncRequest};
use serde::Deserialize;
use utoipa::ToSchema;

pub fn router() -> axum::Router<crate::AppState> {
    axum::Router::new().route(
        "/api/v1/items/:id/playback-sync",
        axum::routing::get(get_playback_sync)
            .put(put_playback_sync)
            .layer(axum::extract::DefaultBodyLimit::max(4096)),
    )
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackSyncIntent {
    Progress,
    Replay,
    Reset,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaybackSyncRequest {
    /// Omit only for progress on a never-recorded item.
    #[schema(minimum = 0)]
    pub base_revision: Option<i64>,
    /// Fresh UUID per immutable mutation. Retry with exactly the same inputs.
    #[schema(format = "uuid")]
    pub mutation_id: String,
    pub intent: PlaybackSyncIntent,
    /// Required for progress and replay; omit for reset.
    #[schema(minimum = 0, maximum = 31536000)]
    pub position_seconds: Option<f64>,
    /// Required for progress and replay; omit for reset.
    #[schema(exclusive_minimum = 0, maximum = 31536000)]
    pub duration_seconds: Option<f64>,
}

impl From<PlaybackSyncRequest> for SyncRequest {
    fn from(body: PlaybackSyncRequest) -> Self {
        Self {
            base_revision: body.base_revision,
            mutation_id: body.mutation_id,
            intent: match body.intent {
                PlaybackSyncIntent::Progress => PlaybackIntent::Progress,
                PlaybackSyncIntent::Replay => PlaybackIntent::Replay,
                PlaybackSyncIntent::Reset => PlaybackIntent::Reset,
            },
            position_seconds: body.position_seconds,
            duration_seconds: body.duration_seconds,
        }
    }
}

/// Discover playback sync by reading an accessible item: version 1, outcome `current`.
/// Missing progress returns a null state, not a 404. Treat unsupported versions as read-only.
#[utoipa::path(
    get, path = "/api/v1/items/{id}/playback-sync",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Viewer snapshot", body = PlaybackSyncResponse),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Missing or inaccessible item"),
        (status = 422, description = "Invalid item id"),
    ), tag = "playback"
)]
pub async fn get_playback_sync(
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    reconcile(playback, auth, id, None).await
}

/// Save against the observed revision. Progress cannot undo completion: use replay
/// against a known completion or reset to clear history. Probed duration wins;
/// below 5% is ignored, at least 95% completes. An identical last accepted mutation
/// returns duplicate; stale or unsafe writes return conflict. Consume the returned
/// snapshot, never rebase an obsolete mutation. Ordering ignores device clocks.
#[utoipa::path(
    put, path = "/api/v1/items/{id}/playback-sync",
    params(("id" = String, Path, description = "Media item id")),
    request_body = PlaybackSyncRequest,
    responses(
        (status = 200, description = "Applied, duplicate, conflict or below_floor", body = PlaybackSyncResponse),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Missing or inaccessible item"),
        (status = 413, description = "Body exceeds 4096 bytes"),
        (status = 422, description = "Invalid id, mutation or seconds"),
    ), tag = "playback"
)]
pub async fn put_playback_sync(
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<PlaybackSyncRequest>,
) -> Result<impl IntoResponse, ApiError> {
    reconcile(playback, auth, id, Some(body.into())).await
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
        [(header::CACHE_CONTROL, "no-store")],
        Json(PlaybackSyncResponse::from_sync(&sync)),
    ))
}
