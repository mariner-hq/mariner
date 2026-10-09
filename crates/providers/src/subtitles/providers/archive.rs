//! Extract the first subtitle file from a provider ZIP archive.
//!
//! SubDL and Podnapisi hand back single-file ZIPs. The extraction is
//! size-capped (a hostile archive must not expand unbounded) — the caller has
//! already capped the compressed bytes. Inflating a 10 MiB payload is
//! CPU-bound, so callers run this on the blocking pool (`spawn_blocking`).

use std::io::{Cursor, Read};

/// Hard cap on the decompressed subtitle size (10 MiB — same as the download
/// cap in the OpenSubtitles provider).
const MAX_EXTRACTED_BYTES: u64 = 10 * 1024 * 1024;

/// Read the first **regular file** entry of a ZIP archive as bytes. Directory
/// entries are skipped (a pack can list a directory first).
pub(crate) fn first_file_from_zip(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("bad zip: {e}"))?;
    let mut selected = None;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|e| format!("zip entry read failed: {e}"))?;
        if entry.is_file() {
            selected = Some(index);
            break;
        }
    }
    let Some(index) = selected else {
        return Err("zip archive has no file entry".to_owned());
    };
    let file = archive
        .by_index(index)
        .map_err(|e| format!("zip entry read failed: {e}"))?;
    // Pre-size from the header (capped — a lying header cannot over-allocate).
    let mut out = Vec::with_capacity(file.size().min(MAX_EXTRACTED_BYTES) as usize);
    file.take(MAX_EXTRACTED_BYTES)
        .read_to_end(&mut out)
        .map_err(|e| format!("zip extract failed: {e}"))?;
    Ok(out)
}
