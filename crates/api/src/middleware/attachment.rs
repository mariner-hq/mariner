//! Tower response middleware for both verified attachment families.

use crate::error::ApiError;
use crate::routes::content_disposition;
use axum::body::Body;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mariner_core::services::download::transfer::VerifiedTransfer;
use mariner_core::services::stream::{ByteRange, ParseRangeResult, StreamService};
use std::sync::Arc;

pub(crate) struct VerifiedAttachment(pub VerifiedTransfer);

impl IntoResponse for VerifiedAttachment {
    fn into_response(self) -> Response {
        // HTTP extensions must be Clone; the layer takes sole ownership.
        let mut response = Response::new(Body::empty());
        response.extensions_mut().insert(Arc::new(self.0));
        response
    }
}

pub(crate) async fn conditional_attachment(
    headers: HeaderMap,
    mut response: Response,
) -> Result<Response, ApiError> {
    let Some(reader) = response.extensions_mut().remove::<Arc<VerifiedTransfer>>() else {
        return Ok(response);
    };
    let transfer =
        Arc::try_unwrap(reader).map_err(|_| ApiError::Internal("shared download reader".into()))?;
    serve_verified(transfer, &headers)
}

/// Conditional attachment serving shares the range parser with legacy reads,
/// but the underlying reader only emits bytes checked against the ticket.
fn serve_verified(transfer: VerifiedTransfer, headers: &HeaderMap) -> Result<Response, ApiError> {
    let matches = |name| {
        let mut values = headers.get_all(name).iter();
        values
            .next()
            .is_some_and(|v| v.as_bytes() == transfer.etag().as_bytes())
            && values.next().is_none()
    };
    if !headers.contains_key(header::IF_MATCH) {
        return Err(ApiError::MissingValidator);
    }
    if !matches(header::IF_MATCH) {
        return Err(ApiError::RepresentationChanged);
    }
    let file = transfer.attachment();
    let size = file.file_size as u64;
    let range = if headers.contains_key(header::IF_RANGE) && !matches(header::IF_RANGE) {
        ParseRangeResult::Full
    } else {
        let mut ranges = headers.get_all(header::RANGE).iter();
        match ranges.next() {
            None => ParseRangeResult::Full,
            Some(raw) => match raw.to_str() {
                Ok(value)
                    if ranges.next().is_none()
                        && !value.contains(',')
                        && value
                            .get(..6)
                            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bytes=")) =>
                {
                    StreamService::parse_range(Some(value), size)
                }
                _ => ParseRangeResult::Unsatisfiable,
            },
        }
    };
    let mut response = Response::builder()
        .header(header::ETAG, transfer.etag())
        .header(header::ACCEPT_RANGES, "bytes");
    let (start, stop) = match range {
        ParseRangeResult::Full => (0, size),
        ParseRangeResult::Partial(ByteRange { start, end }) => {
            response = response
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
            (start, end + 1)
        }
        ParseRangeResult::Unsatisfiable => {
            return response
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                .body(Body::empty())
                .map_err(|e| ApiError::Internal(e.to_string()));
        }
    };
    response = response
        .header(header::CONTENT_TYPE, file.content_type)
        .header(header::CONTENT_LENGTH, stop - start)
        .header(
            header::CONTENT_DISPOSITION,
            content_disposition("attachment", &file.filename),
        );
    let stream =
        futures::stream::try_unfold((transfer, start), move |(reader, offset)| async move {
            if offset == stop {
                return Ok::<_, mariner_core::services::download::transfer::TransferError>(None);
            }
            let (reader, mut bytes) = reader.read_block(offset).await?;
            bytes.truncate((stop - offset).min(bytes.len() as u64) as usize);
            let next = offset + bytes.len() as u64;
            Ok(Some((bytes, (reader, next))))
        });
    response
        .body(Body::from_stream(stream))
        .map_err(|e| ApiError::Internal(e.to_string()))
}
