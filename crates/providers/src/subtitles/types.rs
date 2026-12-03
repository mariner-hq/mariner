//! Subtitle provider query/result types.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The inputs a subtitle search can be matched on. Every field is optional —
/// a provider uses the strongest ids it supports and falls back to title.
#[derive(Debug, Clone, Default)]
pub struct SubtitleQuery {
    /// IMDb id of the top-level title: the movie's id, or the parent show's id
    /// when `season`/`episode` are set.
    pub imdb_id: Option<String>,
    /// TMDb id of the top-level title (the parent show's id for an episode).
    pub tmdb_id: Option<String>,
    pub title: Option<String>,
    pub year: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub languages: Vec<String>,
    /// OpenSubtitles/SubDB file hash of the media file.
    pub file_hash: Option<String>,
    /// Media file size in bytes, paired with `file_hash`.
    pub file_size: Option<i64>,
}

/// One candidate returned by a provider search; nothing is downloaded until the
/// user picks one.
#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleCandidate {
    pub provider: String,
    /// Provider-side file id, used to download and to dedupe stored rows.
    pub provider_file_id: String,
    pub language: Option<String>,
    pub format: Option<String>,
    pub title: Option<String>,
    pub release_name: Option<String>,
    pub hearing_impaired: bool,
    pub forced: bool,
    /// Download count (ranking signal), when reported.
    pub downloads: Option<i64>,
    pub fps: Option<f64>,
    pub uploader: Option<String>,
    pub year: Option<i64>,
}

const HASH_CHUNK: usize = 64 * 1024;

/// Compute the OpenSubtitles / SubDB 64-bit "moviehash":
/// `file_size + Σ u64_le(first 64 KiB) + Σ u64_le(last 64 KiB)`, summing the
/// whole file when it is smaller than two chunks. Returns 16 lowercase hex digits.
pub fn opensubtitles_hash(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut hash = size;
    let mut buf = vec![0u8; HASH_CHUNK];

    let first = file.read(&mut buf)?;
    hash = add_words(hash, &buf[..first]);

    if size > (2 * HASH_CHUNK) as u64 {
        file.seek(SeekFrom::Start(size - HASH_CHUNK as u64))?;
        let last = file.read(&mut buf)?;
        hash = add_words(hash, &buf[..last]);
    }

    Ok(format!("{hash:016x}"))
}

fn add_words(mut hash: u64, bytes: &[u8]) -> u64 {
    for word in bytes.chunks(8) {
        if word.len() < 8 {
            break;
        }
        let mut raw = [0u8; 8];
        raw.copy_from_slice(word);
        hash = hash.wrapping_add(u64::from_le_bytes(raw));
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_deterministic_and_lowercases_hex() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f.bin");
        std::fs::write(&path, b"hello subtitle world").expect("write");
        let a = opensubtitles_hash(&path).expect("hash");
        let b = opensubtitles_hash(&path).expect("hash");
        assert_eq!(a, b);
        assert_eq!(a.len(), 16);
        assert!(
            a.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
    }

    #[test]
    fn hash_changes_with_content() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f.bin");
        // At least one full 8-byte word, so content — not just size — feeds
        // the hash.
        std::fs::write(&path, b"aaaaaaaa").expect("write");
        let a = opensubtitles_hash(&path).expect("hash");
        std::fs::write(&path, b"bbbbbbbb").expect("write");
        let b = opensubtitles_hash(&path).expect("hash");
        assert_ne!(a, b);
    }

    #[test]
    fn hash_includes_file_size() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f.bin");
        std::fs::write(&path, b"aaaa").expect("write");
        let a = opensubtitles_hash(&path).expect("hash");
        std::fs::write(&path, b"aaaaaaaa").expect("write");
        let b = opensubtitles_hash(&path).expect("hash");
        assert_ne!(a, b);
    }
}
