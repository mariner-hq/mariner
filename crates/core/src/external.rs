//! Runtime external-dependency checks (MAR-040).
//!
//! The single-binary distribution does **not** vendor ffmpeg/ffprobe: a GPL
//! ffmpeg build would be incompatible with Mariner's MIT/Apache-2.0 dual
//! license (ADR-007, MAR-042), and maintaining a custom LGPL-only build is a
//! real ongoing cost. They are instead a *required separate install* resolved
//! from `PATH` at runtime — the deliberate split vs the Docker image
//! (MAR-039), which bundles them. See `docs/single-binary.md`.
//!
//! [`check_external_tools`] runs once at startup so a machine missing ffmpeg
//! fails with a single plain-language message instead of panicking later or
//! surfacing a cryptic subprocess error on the first probe/transcode/subtitle
//! request.

use std::env;
use std::ffi::OsStr;
use std::path::PathBuf;
use thiserror::Error;

/// The external executables Mariner shells out to at runtime:
///
/// | Tool | Used by |
/// |---|---|
/// | `ffmpeg` | software transcoding (MAR-028/029), subtitle extraction + WebVTT conversion (MAR-030), HLS segmentation (MAR-031), trickplay sprite generation (MAR-044) |
/// | `ffprobe` | technical probing (MAR-021), embedded-subtitle discovery (MAR-030) |
pub const REQUIRED_EXTERNAL_TOOLS: &[&str] = &["ffmpeg", "ffprobe"];

/// One or more required external tools are missing from `PATH`.
#[derive(Debug, Error, PartialEq, Eq)]
pub struct ExternalToolsError {
    /// The names of the tools that could not be found on `PATH`.
    pub missing: Vec<String>,
}

impl std::fmt::Display for ExternalToolsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "missing required external tool(s) on PATH: {} — ffmpeg/ffprobe are a required \
             separate install for the single-binary distribution (see docs/single-binary.md)",
            self.missing.join(", ")
        )
    }
}

/// Check the current process `PATH` for every tool in [`REQUIRED_EXTERNAL_TOOLS`].
///
/// Returns [`ExternalToolsError`] listing **every** missing tool so the
/// startup message can name them all at once.
pub fn check_external_tools() -> Result<(), ExternalToolsError> {
    check_external_tools_in(env::var_os("PATH").as_deref())
}

/// Same as [`check_external_tools`] with an explicit `PATH` value — injectable
/// for tests (and used by the release smoke test to prove the missing-ffmpeg
/// startup path).
pub fn check_external_tools_in(path_var: Option<&OsStr>) -> Result<(), ExternalToolsError> {
    let dirs: Vec<PathBuf> = match path_var {
        Some(p) => env::split_paths(p).collect(),
        None => Vec::new(),
    };

    let missing: Vec<String> = REQUIRED_EXTERNAL_TOOLS
        .iter()
        .filter(|tool| !is_on_path(tool, &dirs))
        .map(|t| t.to_string())
        .collect();

    if missing.is_empty() {
        Ok(())
    } else {
        Err(ExternalToolsError { missing })
    }
}

/// Whether `tool` resolves to an existing file in one of `dirs` (with the
/// platform's executable suffix, e.g. `.exe` on Windows).
///
/// Existence check only — a file that exists but turns out to be unusable is
/// reported by the subprocess layer's own clear error at call time.
fn is_on_path(tool: &str, dirs: &[PathBuf]) -> bool {
    let exe = format!("{tool}{}", env::consts::EXE_SUFFIX);
    dirs.iter().any(|dir| dir.join(&exe).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Write a stub (possibly empty) file named like `tool` into `dir`.
    fn stub_tool(dir: &std::path::Path, tool: &str) {
        let name = format!("{tool}{}", env::consts::EXE_SUFFIX);
        fs::write(dir.join(name), b"").expect("write stub tool");
    }

    fn path_of(dirs: &[&std::path::Path]) -> std::ffi::OsString {
        env::join_paths(dirs).expect("join paths")
    }

    #[test]
    fn all_tools_present_passes() {
        let dir = tempfile::tempdir().expect("tempdir");
        for tool in REQUIRED_EXTERNAL_TOOLS {
            stub_tool(dir.path(), tool);
        }
        let path = path_of(&[dir.path()]);
        check_external_tools_in(Some(path.as_os_str())).expect("all present → ok");
    }

    #[test]
    fn missing_one_tool_reports_just_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Only ffprobe present — ffmpeg missing.
        stub_tool(dir.path(), "ffprobe");
        let path = path_of(&[dir.path()]);
        let err = check_external_tools_in(Some(path.as_os_str())).expect_err("ffmpeg missing");
        assert_eq!(err.missing, vec!["ffmpeg".to_string()]);
    }

    #[test]
    fn missing_all_tools_reports_all_and_names_them() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = path_of(&[dir.path()]);
        let err = check_external_tools_in(Some(path.as_os_str())).expect_err("nothing present");
        let expected: Vec<String> = REQUIRED_EXTERNAL_TOOLS
            .iter()
            .map(|t| t.to_string())
            .collect();
        assert_eq!(err.missing, expected);

        let msg = err.to_string();
        for tool in REQUIRED_EXTERNAL_TOOLS {
            assert!(
                msg.contains(tool),
                "error message should name {tool}, got: {msg}"
            );
        }
    }

    #[test]
    fn absent_path_means_everything_missing() {
        let err = check_external_tools_in(None).expect_err("no PATH at all");
        assert_eq!(err.missing.len(), REQUIRED_EXTERNAL_TOOLS.len());
    }

    #[test]
    fn empty_path_dir_means_everything_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = path_of(&[dir.path()]);
        let err = check_external_tools_in(Some(path.as_os_str())).expect_err("empty dir");
        assert_eq!(err.missing.len(), REQUIRED_EXTERNAL_TOOLS.len());
    }

    #[test]
    fn tools_are_found_across_multiple_dirs() {
        let d1 = tempfile::tempdir().expect("tempdir");
        let d2 = tempfile::tempdir().expect("tempdir");
        // ffmpeg in the first dir, ffprobe only in the second.
        stub_tool(d1.path(), "ffmpeg");
        stub_tool(d2.path(), "ffprobe");
        let path = path_of(&[d1.path(), d2.path()]);
        check_external_tools_in(Some(path.as_os_str())).expect("found across dirs");
    }

    #[test]
    #[cfg(unix)]
    fn dangling_symlink_is_not_a_present_tool() {
        let dir = tempfile::tempdir().expect("tempdir");
        let name = format!("ffmpeg{}", env::consts::EXE_SUFFIX);
        std::os::unix::fs::symlink(dir.path().join("does-not-exist"), dir.path().join(&name))
            .expect("symlink");
        let path = path_of(&[dir.path()]);
        let err = check_external_tools_in(Some(path.as_os_str())).expect_err("dangling symlink");
        assert!(err.missing.contains(&"ffmpeg".to_string()));
    }
}
