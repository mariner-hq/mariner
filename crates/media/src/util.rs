//! Page-cache eviction for one-shot bulk reads and session teardown.

use std::path::Path;

/// Best-effort page-cache eviction for a file that was just read in one pass
/// (trickplay sprite decode, ffprobe probing).
///
/// cgroup memory accounting charges file-backed pages to the container that read
/// them, and the kernel keeps them until memory pressure arrives. A full-library
/// trickplay pass would otherwise leave the container showing gigabytes of
/// "memory" in `docker stats`/Grafana — reclaimable, but indistinguishable from a
/// leak. Playback reads (direct play / HLS) deliberately do NOT call this: there
/// the cache is useful for seeks and repeat watches.
///
/// `posix_fadvise(POSIX_FADV_DONTNEED)` is Linux-only (not available in
/// macOS's libc); it is only a hint, so an open or advise failure is logged at
/// debug and never propagated.
#[cfg(target_os = "linux")]
pub fn drop_file_page_cache(path: &Path) {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(path)
    {
        Ok(f) => f,
        Err(e) => {
            tracing::debug!(
                path = %path.display(),
                error = %e,
                "page-cache drop skipped (unopenable)"
            );
            return;
        }
    };
    // SAFETY: the fd is valid for the duration of the call; posix_fadvise is
    // async-signal-safe and never blocks on I/O. len 0 = advise the whole file.
    let rc = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    if rc != 0 {
        tracing::debug!(
            path = %path.display(),
            errno = rc,
            "page-cache drop failed (filesystem may not support fadvise)"
        );
    }
}

/// Non-Linux builds have no Linux page-cache control — no-op.
#[cfg(not(target_os = "linux"))]
pub fn drop_file_page_cache(_path: &Path) {}

/// Best-effort page-cache drop for every file under `dir`: an HLS session's
/// segment pages stay counted against the container until the dir is unlinked, so
/// drop them right before `remove_dir_all`. Missing dirs and read errors are
/// ignored — best-effort by design.
pub async fn drop_dir_page_cache(dir: &Path) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };
    loop {
        match entries.next_entry().await {
            Ok(Some(entry)) => {
                if entry
                    .file_type()
                    .await
                    .map(|t| t.is_file())
                    .unwrap_or(false)
                {
                    drop_file_page_cache(&entry.path());
                }
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_file_page_cache_is_lenient_on_missing_file() {
        // Must never panic or propagate for a path that does not exist — it is a
        // best-effort hint on a one-shot bulk read.
        drop_file_page_cache(Path::new("/nonexistent/mariner-fadvise-test"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn drop_file_page_cache_accepts_existing_file() {
        // Read a real file (populating the page cache), then drop it. The syscall
        // semantics are kernel-guaranteed; this guards the open/advise plumbing.
        let path = std::env::temp_dir().join(format!(
            "mariner-fadvise-test-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("t")
                .replace(':', "-")
        ));
        std::fs::write(&path, vec![0u8; 4096]).expect("write fixture");
        let _ = std::fs::read(&path).expect("read fixture");
        drop_file_page_cache(&path);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn drop_dir_page_cache_walks_files_and_is_lenient() {
        // The HLS teardown walks the dir and drops each segment's pages — must
        // never panic for real dirs, missing dirs, or non-dir paths.
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("segments");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("segment_000.ts"), b"x").unwrap();
        std::fs::write(dir.join("master.m3u8"), b"y").unwrap();

        drop_dir_page_cache(&dir).await;

        // Missing dir and a file path (not a dir) are best-effort no-ops.
        drop_dir_page_cache(&tmp.path().join("gone")).await;
        drop_dir_page_cache(&dir.join("segment_000.ts")).await;
    }
}
