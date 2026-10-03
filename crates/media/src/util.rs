//! Page-cache eviction for one-shot bulk reads and session teardown.

use std::path::Path;

/// Best-effort page-cache eviction for a file whose contents were just read
/// in one pass (trickplay sprite decode, ffprobe probing).
///
/// cgroup memory accounting charges file-backed pages to the container that
/// read them, and the kernel keeps them until memory pressure arrives. A
/// full-library trickplay pass decodes whole video files end-to-end, so
/// without this the container shows as holding gigabytes of "memory" long
/// after the work finished — reclaimable, but indistinguishable from a leak
/// in `docker stats`/Grafana. Dropping the pages after a one-shot bulk read
/// keeps the idle footprint honest.
///
/// `posix_fadvise(POSIX_FADV_DONTNEED)` is a hint: a failure to open or
/// advise is logged at debug and ignored — never an error the caller must
/// handle. Playback reads (direct play / HLS) deliberately do NOT call this —
/// the cache is useful there (seek + repeat watch of recent items).
#[cfg(unix)]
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

/// Non-Unix builds have no page-cache control — no-op.
#[cfg(not(unix))]
pub fn drop_file_page_cache(_path: &Path) {}

/// Best-effort page-cache drop for every file under `dir`: the HLS session's
/// segment files' pages stay counted against the container until the dir is
/// unlinked, so drop them at teardown right before `remove_dir_all`. The walk
/// is async (`tokio::fs`, ADR-016); the per-file fadvise is async-signal-safe
/// and never blocks. Missing dirs and read errors are ignored — best-effort
/// by design.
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
        // Must never panic or propagate an error for a path that doesn't exist
        // — it's a best-effort hint on a one-shot bulk read.
        drop_file_page_cache(Path::new("/nonexistent/mariner-fadvise-test"));
    }

    #[cfg(unix)]
    #[test]
    fn drop_file_page_cache_accepts_existing_file() {
        // Read a real file (populating the page cache), then drop — the call
        // must succeed without error. The syscall semantics themselves are
        // kernel-guaranteed; this guards the open/advise plumbing.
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
        // The HLS session teardown walks the dir and drops each segment's
        // pages — must never panic or propagate for real dirs, missing dirs,
        // or non-dir paths.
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
