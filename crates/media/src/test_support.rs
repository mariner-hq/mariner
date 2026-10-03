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

    let path = dir.join("fake-ffprobe");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write fake ffprobe");
    let mut perms = std::fs::metadata(&path)
        .expect("stat fake ffprobe")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).expect("chmod fake ffprobe");
    path
}
