//! NFO sidecar import (`mariner-providers`) — arbitrary XML/bytes.
//!
//! Invariant: a hostile `.nfo` file next to media is attacker-controlled. The
//! importer may reject it (`NfoError`), but must never panic.
//!
//! `mariner_providers::import` is the public API and takes a path, so this
//! target carries a harness-only file shim: the bytes are written to one
//! reused scratch file in the OS temp dir and then imported. There is no
//! in-memory `parse_xml` seam in production code; adding one would be a
//! production change, so the I/O round trip stays in the harness.

#![no_main]

use libfuzzer_sys::fuzz_target;
use mariner_providers::import;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// One scratch path per process, reused for every input so the fuzzer pays one
/// file write per iteration instead of one directory entry per iteration.
fn scratch_file() -> &'static Path {
    static SCRATCH: OnceLock<PathBuf> = OnceLock::new();
    SCRATCH.get_or_init(|| {
        std::env::temp_dir().join(format!("mariner-fuzz-nfo-{}.nfo", std::process::id()))
    })
}

fuzz_target!(|data: &[u8]| {
    let path = scratch_file();
    if std::fs::write(path, data).is_err() {
        return;
    }
    let _ = import(path);
});
