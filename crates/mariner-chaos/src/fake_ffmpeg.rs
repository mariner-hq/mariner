//! Fake `ffmpeg` executables used by the scenarios.
//!
//! The project ships shell-based subprocess fixtures for tests (see
//! `mariner_media::test_support`); the chaos harness needs more varied
//! behaviour (ignore SIGTERM, SIGKILL itself, stall, observe a source
//! unlink), so it writes its own scripts into each scenario's tempdir.

use std::path::{Path, PathBuf};

use crate::{ChaosError, ChaosResult};

/// Write an executable `#!/bin/sh` script into `dir` and return its path.
///
/// Writes to a private name, marks it executable, then renames it into place:
/// rename is atomic, so the path handed to `exec` is never open for writing
/// (a just-written executable can otherwise race its own exec with ETXTBSY
/// under load — the same rule as the media crate's fake ffprobe fixture).
pub fn write_script(dir: &Path, name: &str, body: &str) -> ChaosResult<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    if name.contains('/') || name.contains('\0') {
        return Err(ChaosError::Contract(format!(
            "fake executable name must be a plain file name: {name}"
        )));
    }
    let path = dir.join(name);
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, format!("#!/bin/sh\n{body}\n"))?;
    let mut permissions = std::fs::metadata(&tmp)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tmp, permissions)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// Quote `path` for safe interpolation into a `/bin/sh` script.
pub fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

/// The executable path as the runner's `with_executable` argument.
pub fn executable(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
