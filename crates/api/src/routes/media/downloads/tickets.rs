//! Foreground sessions may issue/revoke. Background requests have a separate
//! credential namespace and never fall back to cookies.

use super::{AuthUser, DownloadId, DownloadService, ItemId};
use crate::error::ApiError;
use crate::middleware::auth::extract_bearer_token;
use crate::routes::dto::{DownloadReadinessResponse, DownloadTicketResponse};
use crate::routes::serve::serve_verified;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use mariner_core::services::DownloadServiceError;
use mariner_core::services::download::transfer::{Resource, Ticket, TransferError};
use tower_http::set_header::SetResponseHeaderLayer;

pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/items/:id/download/original/ticket",
            post(issue_original_ticket).delete(revoke_original_ticket),
        )
        .route(
            "/api/v1/downloads/:id/file/ticket",
            post(issue_prepared_ticket).delete(revoke_prepared_ticket),
        )
        .route(
            "/api/v1/items/:id/download/original/ticket/ready",
            get(await_original_ticket).head(StatusCode::METHOD_NOT_ALLOWED),
        )
        .route(
            "/api/v1/downloads/:id/file/ticket/ready",
            get(await_prepared_ticket).head(StatusCode::METHOD_NOT_ALLOWED),
        )
        .route(
            "/api/v1/items/:id/download/original/transfer",
            get(transfer_original),
        )
        .route(
            "/api/v1/downloads/:id/file/transfer",
            get(transfer_prepared),
        )
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::HeaderName::from_static("x-mariner-download-tickets"),
            HeaderValue::from_static("1"),
        ))
}

impl From<TransferError> for ApiError {
    fn from(error: TransferError) -> Self {
        match error {
            TransferError::Unauthorized => Self::InvalidTicket,
            TransferError::Changed => Self::RepresentationChanged,
            TransferError::Missing
            | TransferError::Download(DownloadServiceError::FileMissing(_)) => {
                Self::NotFound("download unavailable".into())
            }
            TransferError::Busy => Self::TooManyRequests("download capacity reached".into()),
            TransferError::Failed => Self::Internal("download verification failed".into()),
            TransferError::Download(error) => error.into(),
        }
    }
}

fn bearer(headers: &HeaderMap) -> Result<String, ApiError> {
    if headers.get_all(header::AUTHORIZATION).iter().count() != 1 {
        return Err(ApiError::InvalidTicket);
    }
    extract_bearer_token(headers).ok_or(ApiError::InvalidTicket)
}

fn ticket_response(ticket: Ticket) -> Response {
    match DownloadTicketResponse::from_ticket(ticket) {
        Ok(body) => Json(body).into_response(),
        Err(body) => (
            StatusCode::ACCEPTED,
            [(header::RETRY_AFTER, "2")],
            Json(body),
        )
            .into_response(),
    }
}

// Keep both attachment families on exactly the same delegation protocol.
macro_rules! attachment_routes {
    ($variant:ident, $id:ident, $issue:ident, $revoke:ident, $wait:ident, $transfer:ident,
     $ticket_path:tt, $ready_path:tt, $transfer_path:tt) => {
        /// Mint or refresh a ticket using the viewer session. Existing tickets remain valid.
        /// A 202 starts one shared scan; schedule the readiness GET with its bearer.
        /// X-Mariner-Download-Tickets: 1 distinguishes handled responses from unknown routes.
        #[utoipa::path(post, path = $ticket_path, tag = "downloads",
            params(("id" = String, Path)),
            responses(
                (status = 200, description = "Transfer ticket", body = DownloadTicketResponse),
                (status = 202, description = "Indexing; Retry-After: 2", body = DownloadReadinessResponse),
                (status = 401, description = "Session required"),
                (status = 404, description = "Missing, expired, deleted or inaccessible; do not automatically recreate"),
                (status = 409, description = "Preparation incomplete"),
                (status = 412, description = "Representation changed"),
                (status = 422, description = "Invalid id"),
                (status = 429, description = "Capacity reached; retry with backoff")
            )
        )]
        async fn $issue(State(service): State<DownloadService>, auth: AuthUser, Path(id): Path<String>) -> Result<Response, ApiError> {
            let resource = Resource::$variant($id::parse_str(&id)?);
            Ok(ticket_response(service.issue_ticket(&auth.session_token, resource).await?))
        }

        /// Revoke all readiness and transfer tickets for this session and attachment.
        #[utoipa::path(delete, path = $ticket_path, tag = "downloads",
            params(("id" = String, Path)),
            responses(
                (status = 204, description = "Revoked or already absent"),
                (status = 401, description = "Session required"),
                (status = 422, description = "Invalid id")
            )
        )]
        async fn $revoke(State(service): State<DownloadService>, auth: AuthUser, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
            service.revoke_tickets(&auth.session_id, &Resource::$variant($id::parse_str(&id)?)).await;
            Ok(StatusCode::NO_CONTENT)
        }

        /// Wait up to 240 seconds for a content digest. Retry with the same readiness
        /// bearer after disconnect or 202. Only a 200 bearer can fetch bytes.
        #[utoipa::path(get, path = $ready_path, tag = "downloads",
            security(("downloadReadiness" = [])),
            params(("id" = String, Path)),
            responses(
                (status = 200, description = "Transfer ticket", body = DownloadTicketResponse),
                (status = 202, description = "Still indexing; Retry-After: 2", body = DownloadReadinessResponse),
                (status = 401, description = "Invalid, expired or revoked readiness ticket"),
                (status = 404, description = "Missing or inaccessible attachment"),
                (status = 409, description = "Preparation incomplete"),
                (status = 412, description = "Representation changed; mint again"),
                (status = 422, description = "Invalid id"),
                (status = 429, description = "Capacity reached; retry with backoff"),
                (status = 503, description = "Server shutting down; mint again after restart")
            )
        )]
        async fn $wait(State(state): State<crate::AppState>, Path(id): Path<String>, headers: HeaderMap) -> Result<Response, ApiError> {
            let resource = Resource::$variant($id::parse_str(&id)?);
            let token = bearer(&headers)?;
            tokio::select! {
                biased;
                _ = state.shutdown.cancelled() => Err(ApiError::ServiceUnavailable("server shutting down".into())),
                ticket = state.download_service.await_ticket(&token, &resource) => Ok(ticket_response(ticket?)),
            }
        }

        /// Fetch verified bytes with the transfer bearer alone. Append only an exact
        /// 206 range with matching strong ETag and total size. A 200 replaces the file.
        #[utoipa::path(get, path = $transfer_path, tag = "downloads",
            security(("downloadTransfer" = [])),
            params(("id" = String, Path), ("If-Match" = String, Header, description = "Single quoted ticket ETag"),
                ("Range" = Option<String>, Header, description = "One byte range"),
                ("If-Range" = Option<String>, Header, description = "Only a matching strong ETag permits a partial response")),
            responses(
                (status = 200, description = "Full attachment"),
                (status = 206, description = "Verified single byte range"),
                (status = 401, description = "Invalid, expired or revoked transfer ticket"),
                (status = 404, description = "Missing or inaccessible attachment"),
                (status = 409, description = "Preparation incomplete"),
                (status = 412, description = "Representation changed or validator mismatch"),
                (status = 416, description = "Unsatisfiable range"),
                (status = 422, description = "Invalid id"),
                (status = 428, description = "If-Match required"),
                (status = 429, description = "Capacity reached; retry with backoff")
            )
        )]
        async fn $transfer(State(service): State<DownloadService>, Path(id): Path<String>, headers: HeaderMap) -> Result<Response, ApiError> {
            let resource = Resource::$variant($id::parse_str(&id)?);
            let transfer = service.open_transfer(&bearer(&headers)?, &resource).await?;
            serve_verified(transfer, &headers)
        }
    };
}

attachment_routes!(
    Original,
    ItemId,
    issue_original_ticket,
    revoke_original_ticket,
    await_original_ticket,
    transfer_original,
    "/api/v1/items/{id}/download/original/ticket",
    "/api/v1/items/{id}/download/original/ticket/ready",
    "/api/v1/items/{id}/download/original/transfer"
);
attachment_routes!(
    Prepared,
    DownloadId,
    issue_prepared_ticket,
    revoke_prepared_ticket,
    await_prepared_ticket,
    transfer_prepared,
    "/api/v1/downloads/{id}/file/ticket",
    "/api/v1/downloads/{id}/file/ticket/ready",
    "/api/v1/downloads/{id}/file/transfer"
);
