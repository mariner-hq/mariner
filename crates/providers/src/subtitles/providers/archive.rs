//! Extract the first subtitle file from a provider ZIP archive.
//!
//! SubDL and Podnapisi hand back single-file ZIPs. The extraction is
//! size-capped (a hostile archive must not expand unbounded) — the caller has
//! already capped the compressed bytes.

use std::io::{Cursor, Read};

/// Hard cap on the decompressed subtitle size (10 MiB — same as the download
/// cap in the OpenSubtitles provider).
const MAX_EXTRACTED_BYTES: u64 = 10 * 1024 * 1024;

/// Read the first entry of a ZIP archive as bytes.
pub(crate) fn first_file_from_zip(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("bad zip: {e}"))?;
    if archive.is_empty() {
        return Err("zip archive is empty".to_owned());
    }
    let file = archive
        .by_index(0)
        .map_err(|e| format!("zip entry read failed: {e}"))?;
    let mut out = Vec::new();
    file.take(MAX_EXTRACTED_BYTES)
        .read_to_end(&mut out)
        .map_err(|e| format!("zip extract failed: {e}"))?;
    Ok(out)
}
