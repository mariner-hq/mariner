//! Shared subtitle-body reading with a hard running size cap.
//!
//! Providers hand back subtitle files (sometimes as a ZIP). The download host
//! is the least-trusted network surface, so the cap is enforced **while
//! streaming** — a chunked response with no `Content-Length`, or a lying
//! header, can never make the process buffer past the cap before rejecting.

use super::super::error::SubtitleProviderError;

/// Hard cap on a downloaded subtitle payload (10 MiB).
pub(crate) const MAX_SUBTITLE_BYTES: usize = 10 * 1024 * 1024;

/// Stream a response body into memory, erroring the moment the running total
/// exceeds `cap`.
pub(crate) async fn read_capped(
    mut resp: reqwest::Response,
    cap: usize,
) -> Result<Vec<u8>, SubtitleProviderError> {
    if let Some(len) = resp.content_length() {
        if len as usize > cap {
            return Err(exceeds_cap());
        }
    }
    let mut out: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(map_reqwest)? {
        if out.len() + chunk.len() > cap {
            return Err(exceeds_cap());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn exceeds_cap() -> SubtitleProviderError {
    SubtitleProviderError::ProviderFailure("subtitle file exceeds size cap".into())
}

fn map_reqwest(e: reqwest::Error) -> SubtitleProviderError {
    // Drop the URL from the error Display — provider URLs may carry credentials.
    SubtitleProviderError::ProviderFailure(e.without_url().to_string())
}
