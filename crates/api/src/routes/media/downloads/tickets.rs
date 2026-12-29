//! Foreground sessions may issue/revoke. Background requests have a separate
//! credential namespace and never fall back to cookies.

use super::{AuthUser, DownloadId, DownloadService, ItemId};
use crate::error::{ApiError, ErrorBody};
use crate::middleware::attachment::{VerifiedAttachment, conditional_attachment};
use crate::middleware::auth::extract_bearer_token;
use crate::routes::dto::{AttachmentBytes, DownloadReadinessResponse, DownloadTicketResponse};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use mariner_core::services::download::transfer::{Resource, Ticket, TransferError};
use mariner_core::{DownloadAttemptId, services::DownloadServiceError};
use tower_http::set_header::SetResponseHeaderLayer;

const RETRY_AFTER_SECONDS: &str = "2";

// The same minimum delay applies across both resource families. A busy
// response does not reserve a place or predict when a slot will open.
async fn capacity_backoff(mut response: Response) -> Response {
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        response
            .headers_mut()
            .entry(header::RETRY_AFTER)
            .or_insert(HeaderValue::from_static(RETRY_AFTER_SECONDS));
    }
    response
}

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
            get(transfer_original).layer(axum::middleware::map_response(conditional_attachment)),
        )
        .route(
            "/api/v1/downloads/:id/file/transfer",
            get(transfer_prepared).layer(axum::middleware::map_response(conditional_attachment)),
        )
        .layer(axum::middleware::map_response(capacity_backoff))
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
            TransferError::Retired => Self::Conflict(error.to_string()),
            TransferError::Unauthorized => Self::InvalidTicket,
            TransferError::Changed => Self::RepresentationChanged,
            TransferError::Missing
            | TransferError::Download(DownloadServiceError::FileMissing(_)) => {
                Self::NotFound("download unavailable".into())
            }
            TransferError::Busy => Self::TooManyRequests("download capacity reached".into()),
            TransferError::TooLarge => Self::PayloadTooLarge(error.to_string()),
            TransferError::Failed => Self::Internal("download verification failed".into()),
            TransferError::Download(error) => error.into(),
        }
    }
}

fn attempt(headers: &HeaderMap) -> Result<Option<DownloadAttemptId>, ApiError> {
    let mut values = headers.get_all("x-mariner-download-attempt").iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(ApiError::UnprocessableEntity(
            "expected one download attempt".into(),
        ));
    }
    let id = value
        .to_str()
        .map_err(|_| ApiError::UnprocessableEntity("invalid download attempt".into()))?;
    Ok(Some(DownloadAttemptId::parse_str(id)?))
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
            [(header::RETRY_AFTER, RETRY_AFTER_SECONDS)],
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
            params(("id" = String, Path), ("X-Mariner-Download-Attempt" = Option<String>, Header,
                description = "Fresh client UUID for one attempt. Reuse on sequential POST retries and targeted DELETE. Original and latest retry credentials share one grant and expiry. Earlier retry credentials expire; open readers continue.")),
            responses(
                (status = 200, description = "Transfer ticket", body = DownloadTicketResponse),
                (status = 202, description = "Indexing; Retry-After: 2", body = DownloadReadinessResponse, headers(("Retry-After" = String))),
                (status = 401, description = "Session required", body = ErrorBody),
                (status = 404, description = "Missing, expired, deleted or inaccessible; do not automatically recreate", body = ErrorBody),
                (status = 409, description = "Preparation incomplete or attempt retired", body = ErrorBody),
                (status = 412, description = "Representation changed", body = ErrorBody),
                (status = 413, description = "Attachment exceeds the 512 GiB verification limit; do not retry this representation", body = ErrorBody),
                (status = 422, description = "Invalid id", body = ErrorBody),
                (status = 429, description = "Capacity reached; retry with backoff", body = ErrorBody, headers(("Retry-After" = String))),
                (status = 500, description = "Verification failed", body = ErrorBody)
            )
        )]
        async fn $issue(State(service): State<DownloadService>, auth: AuthUser, Path(id): Path<String>, headers: HeaderMap) -> Result<Response, ApiError> {
            let resource = Resource::$variant($id::parse_str(&id)?);
            Ok(ticket_response(service.issue_attempt(&auth.session_token, resource, attempt(&headers)?).await?))
        }

        /// Revoke one attempt, or all tickets for this session and attachment when omitted.
        #[utoipa::path(delete, path = $ticket_path, tag = "downloads",
            params(("id" = String, Path), ("X-Mariner-Download-Attempt" = Option<String>, Header,
                description = "UUID from POST. Blocks late mints for 24 hours or until restart, even if DELETE arrives first.")),
            responses(
                (status = 204, description = "Revoked or already absent"),
                (status = 429, description = "Cancellation record capacity reached; retry with backoff", body = ErrorBody, headers(("Retry-After" = String))),
                (status = 401, description = "Session required", body = ErrorBody),
                (status = 422, description = "Invalid id", body = ErrorBody),
                (status = 500, description = "Session lookup failed", body = ErrorBody)
            )
        )]
        async fn $revoke(State(service): State<DownloadService>, auth: AuthUser, Path(id): Path<String>, headers: HeaderMap) -> Result<StatusCode, ApiError> {
            let resource = Resource::$variant($id::parse_str(&id)?);
            if let Some(id) = attempt(&headers)? {
                service.revoke_attempt(&auth.session_id, resource, id).await?;
            } else {
                service.revoke_tickets(&auth.session_id, &resource).await;
            }
            Ok(StatusCode::NO_CONTENT)
        }

        /// Wait up to 240 seconds for a content digest. Retry with the same readiness
        /// bearer after disconnect or 202. Only a 200 bearer can fetch bytes.
        #[utoipa::path(get, path = $ready_path, tag = "downloads",
            security(("downloadReadiness" = [])),
            params(("id" = String, Path)),
            responses(
                (status = 200, description = "Transfer ticket", body = DownloadTicketResponse),
                (status = 202, description = "Still indexing; Retry-After: 2", body = DownloadReadinessResponse, headers(("Retry-After" = String))),
                (status = 401, description = "Invalid, expired or revoked readiness ticket", body = ErrorBody),
                (status = 404, description = "Missing or inaccessible attachment", body = ErrorBody),
                (status = 409, description = "Preparation incomplete", body = ErrorBody),
                (status = 412, description = "Representation changed; mint again", body = ErrorBody),
                (status = 422, description = "Invalid id", body = ErrorBody),
                (status = 429, description = "Capacity reached; retry with backoff", body = ErrorBody, headers(("Retry-After" = String))),
                (status = 500, description = "Verification failed", body = ErrorBody),
                (status = 503, description = "Server shutting down; mint again after restart", body = ErrorBody)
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
                (status = 200, description = "Full attachment", body = inline(AttachmentBytes), content_type = "*/*",
                    headers(("ETag" = String), ("Content-Length" = i64), ("Accept-Ranges" = String), ("Content-Disposition" = String))),
                (status = 206, description = "Verified single byte range", body = inline(AttachmentBytes), content_type = "*/*",
                    headers(("ETag" = String), ("Content-Length" = i64), ("Accept-Ranges" = String), ("Content-Disposition" = String), ("Content-Range" = String))),
                (status = 401, description = "Invalid, expired or revoked transfer ticket", body = ErrorBody),
                (status = 404, description = "Missing or inaccessible attachment", body = ErrorBody),
                (status = 409, description = "Preparation incomplete", body = ErrorBody),
                (status = 412, description = "Representation changed or validator mismatch", body = ErrorBody),
                (status = 416, description = "Unsatisfiable range", headers(("ETag" = String), ("Accept-Ranges" = String), ("Content-Range" = String))),
                (status = 422, description = "Invalid id", body = ErrorBody),
                (status = 428, description = "If-Match required", body = ErrorBody),
                (status = 429, description = "Capacity reached; retry with backoff", body = ErrorBody, headers(("Retry-After" = String))),
                (status = 500, description = "Verification failed", body = ErrorBody)
            )
        )]
        async fn $transfer(State(service): State<DownloadService>, Path(id): Path<String>, headers: HeaderMap) -> Result<VerifiedAttachment, ApiError> {
            let resource = Resource::$variant($id::parse_str(&id)?);
            let transfer = service.open_transfer(&bearer(&headers)?, &resource).await?;
            Ok(VerifiedAttachment(transfer))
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
