//! Filename parser (`mariner-naming`) — arbitrary bytes and text.
//!
//! Invariant: `parse_filename` is total over every path a scanner can hand it,
//! including non-UTF-8 bytes and multi-byte UTF-8 that used to slice mid
//! code point. It may return `None`, but it must never panic.

#![no_main]

use libfuzzer_sys::fuzz_target;
use mariner_naming::parse_filename;
use mariner_types::LibraryType;
use std::path::Path;

const LIBRARY_TYPES: [LibraryType; 4] = [
    LibraryType::Movie,
    LibraryType::Tv,
    LibraryType::Music,
    LibraryType::Other,
];

fuzz_target!(|data: &[u8]| {
    // Raw OS bytes: a real library path is not guaranteed to be UTF-8.
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let raw = Path::new(OsStr::from_bytes(data));
        for library_type in &LIBRARY_TYPES {
            let _ = parse_filename(raw, library_type);
        }
    }

    // The lossy UTF-8 reading, plus every library type: the parser branches on
    // the type, and each branch has its own slicing rules.
    let lossy = String::from_utf8_lossy(data);
    let text = Path::new(&*lossy);
    for library_type in &LIBRARY_TYPES {
        let _ = parse_filename(text, library_type);
    }
});
