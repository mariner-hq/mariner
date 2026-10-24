#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Subprocess test fixtures for the media layer.

use std::path::{Path, PathBuf};

/// Write an executable fake-`ffprobe` shell script into `dir` that runs
/// `body` when invoked. Lets tests exercise the full subprocess path
/// without a real ffprobe (which may not exist in CI).
///
/// Uses a `#!/bin/sh` shebang — Linux-only (matching the project's target
/// platform).
pub fn write_fake_ffprobe(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    // Write to a private name, make it executable, then rename into place.
    // Rename is atomic, so the path handed to `exec` is never open for
    // writing — a just-written executable can otherwise race its own exec and
    // fail with ETXTBSY under load.
    let path = dir.join("fake-ffprobe");
    let tmp = dir.join(format!("fake-ffprobe.{}.tmp", std::process::id()));
    std::fs::write(&tmp, format!("#!/bin/sh\n{body}\n")).expect("write fake ffprobe");
    let mut perms = std::fs::metadata(&tmp)
        .expect("stat fake ffprobe")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&tmp, perms).expect("chmod fake ffprobe");
    std::fs::rename(&tmp, &path).expect("install fake ffprobe");
    path
}
