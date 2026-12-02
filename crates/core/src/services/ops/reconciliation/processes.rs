//! Orphan-process reconciliation.
//!
//! A hard kill leaves ffmpeg children alive (reparented to init, or reaped by
//! Docker's `init` only when they exit). This module scans `/proc` and stops
//! a process **only** when it can attribute it: the executable is `ffmpeg`
//! and argv references a cache path this server minted. Every other process —
//! a system ffmpeg, another app's encoder, anything whose argv we cannot
//! read — is left untouched, and the paths it holds are protected from the
//! filesystem sweep.

use super::{ORPHAN_KILL_GRACE, ORPHAN_TERM_GRACE, OrphanProcessReport, StartupReport};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

/// Stop ffmpeg processes a previous process left behind, and report which
/// paths are held by processes this server cannot attribute.
pub(super) async fn reconcile_orphan_processes(
    candidate_dirs: &[PathBuf],
    candidate_files: &[PathBuf],
    report: &mut StartupReport,
) -> HashSet<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        report.orphan_processes = OrphanProcessReport {
            supported: true,
            ..report.orphan_processes
        };
        if candidate_dirs.is_empty() && candidate_files.is_empty() {
            return HashSet::new();
        }
        let dirs = candidate_dirs.to_vec();
        let files = candidate_files.to_vec();
        let scan = tokio::task::spawn_blocking(move || scan_processes(&dirs, &files))
            .await
            .unwrap_or_default();
        report.orphan_processes.unattributable_references = scan.unattributable_references;
        let mut protected = scan.protected;
        for process in scan.attributable {
            // A path an unattributable process also holds is never touched.
            let paths: Vec<PathBuf> = process
                .paths
                .into_iter()
                .filter(|path| !protected.contains(path))
                .collect();
            if paths.is_empty() || !process_still_attributable(process.pid, &paths) {
                continue;
            }
            report.orphan_processes.detected += 1;
            match terminate_process(process.pid).await {
                TerminateOutcome::Gone | TerminateOutcome::Terminated => {
                    report.orphan_processes.terminated += 1;
                }
                TerminateOutcome::Unreaped => {
                    report.orphan_processes.unresponsive += 1;
                    // The child may still write: keep its paths.
                    protected.extend(paths);
                }
            }
        }
        protected
    }
    #[cfg(not(target_os = "linux"))]
    {
        // No /proc: the process scan cannot attribute anything, so no process
        // is ever signalled. The filesystem sweep still applies its grace.
        let _ = (candidate_dirs, candidate_files);
        report.orphan_processes.supported = false;
        HashSet::new()
    }
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct ProcessScan {
    attributable: Vec<OrphanProcess>,
    protected: HashSet<PathBuf>,
    unattributable_references: u64,
}

#[cfg(target_os = "linux")]
struct OrphanProcess {
    pid: u32,
    paths: Vec<PathBuf>,
}

/// Match an argv element against the app-minted candidates.
///
/// A session directory candidate matches any path beneath it (ffmpeg writes
/// `master.m3u8` / tier playlists inside); a remux candidate is a file and
/// therefore matches exactly. Canonicalisation resolves the relative paths a
/// relaunched process may see; an argument that does not exist falls back to
/// a lexical match only when it has no `.`/`..` components.
#[cfg(target_os = "linux")]
struct CandidateIndex {
    dirs: Vec<(PathBuf, HashSet<std::ffi::OsString>)>,
    files: HashSet<PathBuf>,
}

#[cfg(target_os = "linux")]
impl CandidateIndex {
    fn new(dirs: &[PathBuf], files: &[PathBuf]) -> Self {
        use std::ffi::OsString;

        let mut grouped: Vec<(PathBuf, HashSet<OsString>)> = Vec::new();
        for dir in dirs {
            let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
                continue;
            };
            match grouped.iter_mut().find(|(root, _)| root == parent) {
                Some((_, names)) => {
                    names.insert(name.to_owned());
                }
                None => {
                    let mut names = HashSet::new();
                    names.insert(name.to_owned());
                    grouped.push((parent.to_path_buf(), names));
                }
            }
        }
        Self {
            dirs: grouped,
            files: files.iter().cloned().collect(),
        }
    }

    fn matches(&self, argument: &std::ffi::OsStr) -> Vec<PathBuf> {
        use std::path::{Component, Path};

        let raw = Path::new(argument);
        let path = std::fs::canonicalize(raw).unwrap_or_else(|_| {
            if raw
                .components()
                .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
            {
                PathBuf::new()
            } else {
                raw.to_path_buf()
            }
        });
        if path.as_os_str().is_empty() {
            return Vec::new();
        }
        let mut matched = Vec::new();
        if self.files.contains(&path) {
            matched.push(path.clone());
        }
        for (root, names) in &self.dirs {
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            if let Some(name) = relative.components().next() {
                let name = name.as_os_str();
                if names.contains(name) {
                    matched.push(root.join(name));
                }
            }
        }
        matched
    }
}

#[cfg(target_os = "linux")]
fn scan_processes(candidate_dirs: &[PathBuf], candidate_files: &[PathBuf]) -> ProcessScan {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let index = CandidateIndex::new(candidate_dirs, candidate_files);
    let self_pid = std::process::id();
    let mut scan = ProcessScan::default();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return scan;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        let args: Vec<&OsStr> = cmdline
            .split(|byte| *byte == 0)
            .filter(|arg| !arg.is_empty())
            .map(OsStr::from_bytes)
            .collect();
        let Some(executable) = args.first() else {
            continue;
        };
        // Attribution is narrow: the app spawns ffmpeg with the session /
        // remux output as the LAST argument. A candidate appearing only as an
        // input (a user's ffmpeg reading a cached file) is not ours to kill;
        // it protects the path instead.
        let mut matched = Vec::new();
        for argument in args.iter().skip(1) {
            matched.extend(index.matches(argument));
        }
        matched.sort();
        matched.dedup();
        if matched.is_empty() {
            continue;
        }
        let mut output = args
            .last()
            .map(|argument| index.matches(argument))
            .unwrap_or_default();
        output.sort();
        output.dedup();
        if !output.is_empty()
            && std::path::Path::new(executable).file_name() == Some(OsStr::new("ffmpeg"))
        {
            scan.attributable.push(OrphanProcess { pid, paths: output });
        } else {
            scan.unattributable_references += 1;
            scan.protected.extend(matched);
        }
    }
    scan
}

#[cfg(target_os = "linux")]
fn process_still_attributable(pid: u32, paths: &[PathBuf]) -> bool {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    if !process_alive(pid) {
        return false;
    }
    let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
        return false;
    };
    let args: Vec<&OsStr> = cmdline
        .split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .map(OsStr::from_bytes)
        .collect();
    let Some(executable) = args.first() else {
        return false;
    };
    if std::path::Path::new(executable).file_name() != Some(OsStr::new("ffmpeg")) {
        return false;
    }
    // The output is the last argument (same shape the spawn sites build).
    args.last().is_some_and(|argument| {
        let path = std::fs::canonicalize(argument).unwrap_or_else(|_| PathBuf::from(argument));
        paths.iter().any(|candidate| path.starts_with(candidate))
    })
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TerminateOutcome {
    /// The pid was already gone before any signal was sent.
    Gone,
    /// The process exited after `SIGTERM` or `SIGKILL`.
    Terminated,
    /// The process did not disappear inside the bounded window.
    Unreaped,
}

#[cfg(target_os = "linux")]
async fn terminate_process(pid: u32) -> TerminateOutcome {
    if !process_alive(pid) {
        return TerminateOutcome::Gone;
    }
    // SAFETY: `kill` is async-signal-safe and only reads the integer pid; the
    // pid came from /proc and was re-attributed immediately before this call.
    let sent = unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    if sent != 0 && !process_alive(pid) {
        return TerminateOutcome::Gone;
    }
    if wait_for_exit(pid, ORPHAN_TERM_GRACE).await {
        return TerminateOutcome::Terminated;
    }
    // SAFETY: same contract as the SIGTERM call above; `SIGKILL` cannot be
    // ignored and touches no caller memory.
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
    if wait_for_exit(pid, ORPHAN_KILL_GRACE).await {
        TerminateOutcome::Terminated
    } else {
        TerminateOutcome::Unreaped
    }
}

#[cfg(target_os = "linux")]
fn process_alive(pid: u32) -> bool {
    // SAFETY: signal 0 performs only an existence/permission check; no signal
    // is delivered and no caller memory is touched.
    let result = unsafe { libc::kill(pid as i32, 0) };
    if result == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(target_os = "linux")]
async fn wait_for_exit(pid: u32, within: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        if !process_alive(pid) {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
