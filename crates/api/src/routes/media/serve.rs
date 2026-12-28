//! Shared file-serving helper with Range support for attachment-style files.

use crate::error::ApiError;
use crate::routes::content_disposition;
use axum::body::Body;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use mariner_core::services::download::transfer::VerifiedTransfer;
use mariner_core::services::stream::{ByteRange, ParseRangeResult, StreamService};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

/// Conditional attachment serving shares the range parser with legacy reads,
/// but the underlying reader only emits bytes checked against the ticket.
pub(super) fn serve_verified(
    transfer: VerifiedTransfer,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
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

/// Serve `path` as an attachment with Range support.
///
/// `filename` is used for `Content-Disposition`; `file_size` must match the
/// file on disk; `content_type` is the media type sent on 200/206 responses.
pub async fn serve_file(
    path: &std::path::Path,
    filename: &str,
    file_size: i64,
    content_type: &str,
    request_headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let range_header = request_headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok());

    let range_result = StreamService::parse_range(range_header, file_size as u64);

    match range_result {
        ParseRangeResult::Partial(ByteRange { start, end }) => {
            let length = end - start + 1;
            let mut reader = tokio::io::BufReader::new(file);
            reader
                .seek(std::io::SeekFrom::Start(start))
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?;

            let stream = ReaderStream::with_capacity(reader.take(length), 64 * 1024);

            Ok(Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, content_type)
                .header(header::CONTENT_LENGTH, length)
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {}-{}/{}", start, end, file_size),
                )
                .header(
                    header::CONTENT_DISPOSITION,
                    content_disposition("attachment", filename),
                )
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::from_stream(stream))
                .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?)
        }
        ParseRangeResult::Unsatisfiable => Ok(Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{}", file_size))
            .body(Body::empty())
            .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?),
        ParseRangeResult::Full => {
            let stream = ReaderStream::with_capacity(file, 64 * 1024);
            Ok(Response::builder()
                .header(header::CONTENT_TYPE, content_type)
                .header(header::CONTENT_LENGTH, file_size)
                .header(
                    header::CONTENT_DISPOSITION,
                    content_disposition("attachment", filename),
                )
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::from_stream(stream))
                .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?)
        }
    }
}
