//! Producer liveness, playlist accounting, and segment-eviction helpers for the
//! HLS session supervisor. Pure filesystem/process observation; the async
//! lifecycle orchestration lives in the parent module.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// A cheap signature of the files ffmpeg writes. Directory mtimes are excluded
/// because HTTP serving touches the session directory mtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct OutputSignature {
    newest_mtime_ns: u128,
    newest_len: u64,
    total_bytes: u64,
    files: u64,
}

/// Walk the session dir and compute its output signature. Missing dirs are an
/// empty signature (the session is already gone).
pub(crate) async fn output_signature(session_dir: &Path) -> OutputSignature {
    let mut signature = OutputSignature::default();
    collect_signature(session_dir, &mut signature).await;
    signature
}

async fn collect_signature(dir: &Path, signature: &mut OutputSignature) {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(_) => return,
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let file_type = match entry.file_type().await {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            // Box the recursive future so deeply nested cache trees do not
            // create arbitrarily large stack frames.
            Box::pin(collect_signature(&entry.path(), signature)).await;
        } else if file_type.is_file()
            && let Ok(meta) = entry.metadata().await
        {
            let len = meta.len();
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            signature.total_bytes = signature.total_bytes.saturating_add(len);
            signature.files = signature.files.saturating_add(1);
            if mtime_ns > signature.newest_mtime_ns
                || (mtime_ns == signature.newest_mtime_ns && len > signature.newest_len)
            {
                signature.newest_mtime_ns = mtime_ns;
                signature.newest_len = len;
            }
        }
    }
}

/// Child CPU time (utime + stime in clock ticks) from Linux `/proc`. `None`
/// means the platform or process cannot supply a reliable reading; the stall
/// watchdog then fails safe instead of using output-only evidence.
pub(crate) async fn child_cpu_ticks(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let stat = tokio::fs::read_to_string(format!("/proc/{pid}/stat"))
            .await
            .ok()?;
        let (_, after_comm) = stat.rsplit_once(')')?;
        let fields: Vec<&str> = after_comm.split_whitespace().collect();
        // after_comm starts at field 3 (state); utime is field 14 (index 11),
        // stime is field 15 (index 12).
        let utime = fields.get(11)?.parse::<u64>().ok()?;
        let stime = fields.get(12)?.parse::<u64>().ok()?;
        Some(utime.saturating_add(stime))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// Total regular-file bytes under `dir` (without following symlinks).
pub(crate) async fn dir_bytes(dir: &Path) -> u64 {
    let mut total = 0_u64;
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(_) => return 0,
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let file_type = match entry.file_type().await {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            total = total.saturating_add(Box::pin(dir_bytes(&entry.path())).await);
        } else if file_type.is_file()
            && let Ok(meta) = entry.metadata().await
        {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// Total bytes across direct session directories under the cache root.
pub(crate) async fn cache_root_bytes(cache_dir: &Path) -> u64 {
    let mut total = 0_u64;
    let mut entries = match tokio::fs::read_dir(cache_dir).await {
        Ok(entries) => entries,
        Err(_) => return 0,
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let file_type = match entry.file_type().await {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            total = total.saturating_add(dir_bytes(&entry.path()).await);
        }
    }
    total
}

#[derive(Debug, Clone)]
pub(crate) struct PlaylistSegment {
    pub file_name: String,
    pub path: PathBuf,
    pub end_seconds: f64,
}

/// Parse every tier playlist in the session, returning the closed segments with
/// their cumulative end time (seconds relative to the session anchor).
pub(crate) async fn playlist_segments(session_dir: &Path) -> Vec<PlaylistSegment> {
    let mut out = Vec::new();
    let mut entries = match tokio::fs::read_dir(session_dir).await {
        Ok(entries) => entries,
        Err(_) => return out,
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let file_type = match entry.file_type().await {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if !file_type.is_dir() {
            continue;
        }
        let tier_dir = entry.path();
        let Ok(playlist) = tokio::fs::read_to_string(tier_dir.join("playlist.m3u8")).await else {
            continue;
        };
        let mut elapsed = 0.0_f64;
        let mut duration = 0.0_f64;
        for line in playlist.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXTINF:") {
                duration = rest
                    .split(',')
                    .next()
                    .and_then(|value| value.trim().parse::<f64>().ok())
                    .unwrap_or(0.0)
                    .max(0.0);
                continue;
            }
            if line.starts_with('#') {
                continue;
            }
            elapsed += duration;
            out.push(PlaylistSegment {
                file_name: line.to_string(),
                path: tier_dir.join(line),
                end_seconds: elapsed,
            });
            duration = 0.0;
        }
    }
    out
}

/// End time of the newest segment referenced by any tier playlist.
pub(crate) async fn newest_encoded_seconds(session_dir: &Path) -> Option<f64> {
    playlist_segments(session_dir)
        .await
        .into_iter()
        .map(|segment| segment.end_seconds)
        .fold(None, |newest, seconds| {
            Some(match newest {
                Some(current) if current >= seconds => current,
                _ => seconds,
            })
        })
}

/// Media-window end time for one segment file (`1080p/segment_000.ts`).
pub(crate) async fn segment_end_seconds(session_dir: &Path, file_path: &str) -> Option<f64> {
    let relative = file_path.trim_start_matches('/');
    let (tier, file_name) = relative.split_once('/')?;
    let playlist = tokio::fs::read_to_string(session_dir.join(tier).join("playlist.m3u8"))
        .await
        .ok()?;
    let mut elapsed = 0.0_f64;
    let mut duration = 0.0_f64;
    for line in playlist.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            duration = rest
                .split(',')
                .next()
                .and_then(|value| value.trim().parse::<f64>().ok())
                .unwrap_or(0.0)
                .max(0.0);
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        elapsed += duration;
        if line == file_name {
            return Some(elapsed);
        }
        duration = 0.0;
    }
    None
}

/// Delete the oldest closed segment groups whose end time is at or before
/// `cutoff_end_seconds`, until `current_bytes` drops to `max_bytes`. A group is
/// every tier's copy of the same media segment so renditions stay aligned; a
/// group with any in-flight path is skipped. Returns bytes removed.
pub(crate) async fn evict_consumed_segments(
    session_dir: &Path,
    cutoff_end_seconds: f64,
    protected: &HashSet<PathBuf>,
    current_bytes: u64,
    max_bytes: u64,
) -> u64 {
    let mut segments: Vec<PlaylistSegment> = playlist_segments(session_dir)
        .await
        .into_iter()
        .filter(|segment| segment.end_seconds <= cutoff_end_seconds + 1e-6)
        .collect();
    if segments.is_empty() {
        return 0;
    }
    segments.sort_by(|a, b| {
        a.end_seconds
            .partial_cmp(&b.end_seconds)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.file_name.cmp(&b.file_name))
    });

    let mut removed = 0_u64;
    let mut groups: Vec<Vec<PlaylistSegment>> = Vec::new();
    for segment in segments {
        let key = (segment.end_seconds * 1_000.0).round() as i64;
        if let Some(group) = groups.last_mut()
            && group
                .first()
                .map(|first| (first.end_seconds * 1_000.0).round() as i64)
                == Some(key)
        {
            group.push(segment);
        } else {
            groups.push(vec![segment]);
        }
    }

    'groups: for group in groups {
        if current_bytes.saturating_sub(removed) <= max_bytes {
            break;
        }
        if group
            .iter()
            .any(|segment| protected.contains(&segment.path))
        {
            continue;
        }
        let mut group_bytes = 0_u64;
        for segment in &group {
            if let Ok(meta) = tokio::fs::metadata(&segment.path).await {
                group_bytes = group_bytes.saturating_add(meta.len());
            }
        }
        for segment in &group {
            if let Err(error) = tokio::fs::remove_file(&segment.path).await
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(
                    path = %segment.path.display(),
                    error = %error,
                    "failed to evict HLS segment"
                );
                continue 'groups;
            }
        }
        removed = removed.saturating_add(group_bytes);
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn write_playlist(dir: &Path, tier: &str, count: usize, bytes: usize) {
        let tier_dir = dir.join(tier);
        tokio::fs::create_dir_all(&tier_dir).await.unwrap();
        let mut playlist = String::from("#EXTM3U\n");
        for index in 0..count {
            let name = format!("segment_{index:03}.ts");
            tokio::fs::write(tier_dir.join(&name), vec![1u8; bytes])
                .await
                .unwrap();
            playlist.push_str(&format!("#EXTINF:6.0,\n{name}\n"));
        }
        tokio::fs::write(tier_dir.join("playlist.m3u8"), playlist)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn output_signature_ignores_directory_mtime_but_detects_file_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sess");
        tokio::fs::create_dir_all(dir.join("720p")).await.unwrap();
        let before = output_signature(&dir).await;
        // Touching the directory mtime (HTTP keepalive) is not producer progress.
        tokio::fs::File::open(&dir)
            .await
            .unwrap()
            .into_std()
            .await
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(5)),
            )
            .unwrap();
        let touched = output_signature(&dir).await;
        assert_eq!(touched, before);

        let file = dir.join("720p").join("segment_000.ts");
        tokio::fs::write(&file, b"one").await.unwrap();
        let after_write = output_signature(&dir).await;
        assert_ne!(after_write, before);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(5);
        tokio::fs::File::options()
            .write(true)
            .open(&file)
            .await
            .unwrap()
            .set_times(tokio::fs::FileTimes::new().set_modified(old))
            .await
            .unwrap();
        assert_ne!(output_signature(&dir).await, after_write);
    }

    #[tokio::test]
    async fn eviction_removes_oldest_tier_aligned_groups_up_to_target() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sess");
        write_playlist(&dir, "1080p", 4, 100).await;
        write_playlist(&dir, "720p", 4, 100).await;
        let total = dir_bytes(&dir).await;
        let removed = evict_consumed_segments(&dir, 12.0, &HashSet::new(), total, 0).await;
        assert!(removed >= 400, "two tier-aligned groups (400 bytes)");
        for tier in ["1080p", "720p"] {
            assert!(!dir.join(tier).join("segment_000.ts").exists());
            assert!(!dir.join(tier).join("segment_001.ts").exists());
            assert!(dir.join(tier).join("segment_002.ts").exists());
        }
    }

    #[tokio::test]
    async fn eviction_skips_inflight_segment_group() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sess");
        write_playlist(&dir, "720p", 3, 100).await;
        let total = dir_bytes(&dir).await;
        let protected = HashSet::from([dir.join("720p").join("segment_000.ts")]);
        let removed = evict_consumed_segments(&dir, 18.0, &protected, total, 0).await;
        assert!(dir.join("720p").join("segment_000.ts").exists());
        assert!(!dir.join("720p").join("segment_001.ts").exists());
        assert!(removed > 0);
    }

    #[tokio::test]
    async fn child_cpu_ticks_reads_self_on_linux() {
        #[cfg(target_os = "linux")]
        {
            let ticks = child_cpu_ticks(std::process::id()).await;
            assert!(
                ticks.is_some(),
                "Linux /proc must expose the process CPU ticks"
            );
        }
    }
}
