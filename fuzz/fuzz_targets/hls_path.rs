//! HLS path guard (`mariner-media`) — arbitrary session/file path segments.
//!
//! Invariant: an accepted path is always lexically inside the session
//! directory, carries no `..` component, and has no NUL byte. Accepting an
//! absolute path or a traversal is the vulnerability this target hunts.

#![no_main]

use libfuzzer_sys::fuzz_target;
use mariner_media::hls::{is_valid_session_id, resolve_session_file_path};
use std::path::{Component, Path};

/// A realistic session directory; the guard is purely lexical, so the exact
/// prefix does not matter beyond being absolute.
const SESSION_DIR: &str = "/var/cache/mariner/hls/sessions/6f1c6f0e-2b9a-4c5e-9f1e-7a0d1c2b3a4d";

fuzz_target!(|data: &[u8]| {
    let segment = String::from_utf8_lossy(data);

    if let Some(resolved) = resolve_session_file_path(Path::new(SESSION_DIR), &segment) {
        assert!(
            resolved.starts_with(SESSION_DIR),
            "escape accepted: {segment:?} -> {resolved:?}"
        );
        assert!(
            !resolved
                .components()
                .any(|c| matches!(c, Component::ParentDir)),
            "parent component accepted: {segment:?} -> {resolved:?}"
        );
        assert!(
            !resolved.to_string_lossy().contains('\0'),
            "NUL accepted: {segment:?} -> {resolved:?}"
        );
    }

    // A valid session id is a UUID: it must never contain a separator, a dot
    // segment, or a NUL — it is joined into the cache dir by the caller.
    if is_valid_session_id(&segment) {
        assert!(
            !segment.contains(['/', '\\', '\0']),
            "session id accepted with a path metacharacter: {segment:?}"
        );
    }
});
