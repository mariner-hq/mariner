//! Runtime external-dependency checks. The single-binary distribution does not
//! vendor ffmpeg/ffprobe: a GPL build would clash with Mariner's MIT/Apache-2.0
//! license, so they are a required separate install resolved from `PATH` (the
//! Docker image does bundle them — see `docs/deployment.md`).
//!
//! [`check_external_tools`] runs once at startup so a missing ffmpeg fails with one
//! plain-language message instead of a cryptic subprocess error on first use.

use std::env;
use std::ffi::OsStr;
use std::path::PathBuf;
use thiserror::Error;

/// The external executables Mariner shells out to: `ffmpeg` for transcoding,
/// subtitle conversion, HLS, and trickplay; `ffprobe` for probing and embedded
/// subtitle discovery.
pub const REQUIRED_EXTERNAL_TOOLS: &[&str] = &["ffmpeg", "ffprobe"];

/// One or more required external tools are missing from `PATH`.
#[derive(Debug, Error, PartialEq, Eq)]
pub struct ExternalToolsError {
    /// The tool names that could not be found, e.g. `["ffmpeg"]`.
    pub missing: Vec<String>,
}

impl std::fmt::Display for ExternalToolsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "missing required external tool(s) on PATH: {} — ffmpeg/ffprobe are a required \
             separate install for the single-binary distribution (see docs/deployment.md)",
            self.missing.join(", ")
        )
    }
}

/// Check the current process `PATH` for every tool in [`REQUIRED_EXTERNAL_TOOLS`].
/// Every missing tool is listed so the startup message can name them all at once.
pub fn check_external_tools() -> Result<(), ExternalToolsError> {
    check_external_tools_in(env::var_os("PATH").as_deref())
}

/// Same as [`check_external_tools`] with an explicit `PATH` — injectable for tests,
/// and used by the release smoke test to prove the missing-ffmpeg startup path.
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

/// Whether `tool` resolves to an existing file in one of `dirs`, using the
/// platform's executable suffix. Existence only — an unusable binary is reported by
/// the subprocess layer's own error at call time.
fn is_on_path(tool: &str, dirs: &[PathBuf]) -> bool {
    let exe = format!("{tool}{}", env::consts::EXE_SUFFIX);
    dirs.iter().any(|dir| dir.join(&exe).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
