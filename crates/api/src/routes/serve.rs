//! Shared file-serving helper with Range support.
//!
//! Extracted from the downloads route when backups gained a second consumer
//! (ADR-059: two consumers justify the extraction). Both consumers serve
//! attachment-style files with byte-range support.

use crate::error::ApiError;
use axum::body::Body;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use mariner_core::services::stream::{ByteRange, ParseRangeResult, StreamService};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

/// Build a `Content-Disposition` value that survives non-ASCII filenames
/// (audit finding L31): the ASCII `filename` fallback plus the RFC 5987
/// percent-encoded `filename*` form. A raw non-ASCII name would fail
/// `HeaderValue::from_str` and 500 the request.
fn content_disposition(filename: &str) -> String {
    if filename.is_ascii() {
        format!("attachment; filename=\"{filename}\"")
    } else {
        format!(
            "attachment; filename=\"download\"; filename*=UTF-8''{}",
            percent_encode_attr_chars(filename)
        )
    }
}

/// Percent-encode a UTF-8 string into the RFC 5987 `attr-char` set.
fn percent_encode_attr_chars(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        let is_attr_char = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            );
        if is_attr_char {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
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
                .header(header::CONTENT_DISPOSITION, content_disposition(filename))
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
                .header(header::CONTENT_DISPOSITION, content_disposition(filename))
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::from_stream(stream))
                .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?)
        }
    }
}
