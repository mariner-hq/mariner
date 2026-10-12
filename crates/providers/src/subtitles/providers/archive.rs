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
    // Pre-size from the header (capped — a lying header cannot over-allocate),
    // then read one byte past the cap so an oversized entry is an error, not a
    // silently truncated (corrupt) subtitle.
    let mut out = Vec::with_capacity(file.size().min(MAX_EXTRACTED_BYTES) as usize);
    file.take(MAX_EXTRACTED_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("zip extract failed: {e}"))?;
    if out.len() as u64 > MAX_EXTRACTED_BYTES {
        return Err("zip entry exceeds the size cap".to_owned());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_bytes(entries: &[(&str, Option<&[u8]>)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buf);
            let options = zip::write::SimpleFileOptions::default();
            for (name, content) in entries {
                match content {
                    Some(bytes) => {
                        writer.start_file(*name, options).expect("start file");
                        writer.write_all(bytes).expect("write");
                    }
                    None => {
                        writer.add_directory(*name, options).expect("add dir");
                    }
                }
            }
            writer.finish().expect("finish");
        }
        buf.into_inner()
    }

    #[test]
    fn skips_a_leading_directory_entry() {
        let bytes = zip_bytes(&[
            ("subs/", None),
            (
                "subs/Movie.srt",
                Some(b"1\n00:00:01,000 --> 00:00:03,000\nhi\n\n"),
            ),
        ]);
        let out = first_file_from_zip(&bytes).expect("extract");
        assert_eq!(out, b"1\n00:00:01,000 --> 00:00:03,000\nhi\n\n");
    }

    #[test]
    fn directory_only_archive_is_an_error() {
        let bytes = zip_bytes(&[("subs/", None)]);
        assert!(first_file_from_zip(&bytes).is_err());
    }
}
