//! HLS adaptive-bitrate streaming — segment generation + manifest layer.
//!
//! Builds on the transcoding encoder mappings but replaces the stdout-pipe
//! ffmpeg invocation with a segmented HLS output that writes `.m3u8` and `.ts`
//! files to disk, so clients can adapt quality to available bandwidth.
//!
//! # Rendition ladder (fixed, v1)
//!
//! Three quality tiers, capped at source resolution (no upscaling):
//!
//! | Tier  | Resolution | Video bitrate |
//! |-------|------------|---------------|
//! | 1080p | 1920×1080  | 5000 kbps     |
//! | 720p  | 1280×720   | 2800 kbps     |
//! | 480p  | 854×480    | 1400 kbps     |
//!
//! # Session layout
//!
//! ```text
//! {cache_dir}/{session_uuid}/
//!   master.m3u8          ← generated after ffmpeg finishes
//!   1080p/
//!     playlist.m3u8      ← ffmpeg variant playlist
//!     segment_000.ts
//!     ...
//!   720p/  ...
//!   480p/  ...
//! ```
//!
//! # Host dependency
//!
//! Requires ffmpeg on `PATH`. The executable is resolved at runtime (not at
//! compile time) — same pattern as `crate::transcode` and `crate::probe`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use thiserror::Error;
use tokio::process::Command;
use tracing;

// ---------------------------------------------------------------------------
// Rendition ladder
// ---------------------------------------------------------------------------

/// A single quality tier in the fixed rendition ladder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenditionTier {
    /// Human-readable label, e.g. `"1080p"`.
    pub name: &'static str,
    /// Target width in pixels.
    pub width: u32,
    /// Target height in pixels.
    pub height: u32,
    /// Target video bitrate in kbps.
    pub video_bitrate_kbps: u32,
    /// Target average bandwidth in bps (for the `#EXT-X-STREAM-INF` tag).
    pub bandwidth: u32,
}

/// Fixed rendition ladder for v1: three tiers (1080p, 720p, 480p).
///
/// Audio bitrate is fixed at 128 kbps for all tiers (AAC).
pub const RENDITION_LADDER: &[RenditionTier] = &[
    RenditionTier {
        name: "1080p",
        width: 1920,
        height: 1080,
        video_bitrate_kbps: 5000,
        // video + audio + ~10% overhead
        bandwidth: 5_800_000,
    },
    RenditionTier {
        name: "720p",
        width: 1280,
        height: 720,
        video_bitrate_kbps: 2800,
        bandwidth: 3_300_000,
    },
    RenditionTier {
        name: "480p",
        width: 854,
        height: 480,
        video_bitrate_kbps: 1400,
        bandwidth: 1_700_000,
    },
];

/// Filter the rendition ladder to tiers that don't exceed the source
/// resolution (no upscaling). Returns the active tiers in order.
pub fn active_tiers(source_height: u32) -> Vec<&'static RenditionTier> {
    RENDITION_LADDER
        .iter()
        .filter(|t| t.height <= source_height)
        .collect()
}

// ---------------------------------------------------------------------------
// Session handle
// ---------------------------------------------------------------------------

/// A running HLS transcode process.
///
/// The child process is killed when the handle is dropped — same lifetime
/// contract as [`crate::transcode::TranscodeSession`].
pub struct HlsTranscodeHandle {
    child: tokio::process::Child,
    /// The session directory (used by cleanup to kill + remove).
    session_dir: PathBuf,
}

impl std::fmt::Debug for HlsTranscodeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HlsTranscodeHandle")
            .field("child_id", &self.child.id())
            .field("session_dir", &self.session_dir)
            .finish()
    }
}

impl HlsTranscodeHandle {
    /// Wait for the transcode to finish and return its exit status.
    pub async fn wait(mut self) -> std::io::Result<std::process::ExitStatus> {
        self.child.wait().await
    }

    /// The session directory where segments and playlists are written.
    pub fn session_dir(&self) -> &Path {
        &self.session_dir
    }
}

impl Drop for HlsTranscodeHandle {
    fn drop(&mut self) {
        if let Err(e) = self.child.start_kill() {
            tracing::warn!(
                child_id = self.child.id(),
                error = %e,
                "failed to kill HLS transcode process on drop"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors from the HLS transcoding layer.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum HlsError {
    /// ffmpeg was not found on `PATH`.
    #[error("ffmpeg not found on PATH")]
    FfmpegNotFound,

    /// The ffmpeg process could not be spawned.
    #[error("failed to spawn ffmpeg: {0}")]
    SpawnError(String),

    /// The source has no video stream (required for HLS — audio-only not supported in v1).
    #[error("source has no video stream; audio-only HLS is not supported in v1")]
    NoVideoStream,

    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    IoError(String),

    /// The source resolution couldn't be determined (needed for tier capping).
    #[error("cannot determine source resolution")]
    UnknownResolution,
}

// ---------------------------------------------------------------------------
// ffmpeg HLS command construction
// ---------------------------------------------------------------------------

/// Build and spawn an ffmpeg process that produces HLS segmented output.
///
/// # Arguments
/// * `input` — path to the source media file.
/// * `output_dir` — session directory; tier subdirs are created inside it.
/// * `tiers` — active rendition tiers (already filtered/capped).
/// * `video_encoder` — ffmpeg video encoder name (e.g. `"libx264"`, `"h264_nvenc"`).
/// * `audio_encoder` — ffmpeg audio encoder name (e.g. `"aac"`).
///
/// # Returns
/// A [`HlsTranscodeHandle`] wrapping the running child process.
pub async fn start_hls_transcode(
    input: &Path,
    output_dir: &Path,
    tiers: &[&RenditionTier],
    video_encoder: &str,
    audio_encoder: &str,
) -> Result<HlsTranscodeHandle, HlsError> {
    if tiers.is_empty() {
        return Err(HlsError::NoVideoStream);
    }

    // Create tier subdirectories before ffmpeg starts writing into them.
    for tier in tiers {
        let tier_dir = output_dir.join(tier.name);
        tokio::fs::create_dir_all(&tier_dir).await.map_err(|e| {
            HlsError::IoError(format!(
                "failed to create tier dir {}: {e}",
                tier_dir.display()
            ))
        })?;
    }

    // Build filter_complex: split + scale each tier.
    let mut filter_parts = Vec::with_capacity(tiers.len() + 1);
    let split_labels: Vec<String> = (0..tiers.len()).map(|i| format!("v{i}")).collect();
    filter_parts.push(format!(
        "[0:v]split={}{}",
        tiers.len(),
        split_labels
            .iter()
            .map(|l| format!("[{l}]"))
            .collect::<Vec<_>>()
            .join("")
    ));
    for (i, tier) in tiers.iter().enumerate() {
        filter_parts.push(format!(
            "[v{i}]scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2[v{i}out]",
            w = tier.width,
            h = tier.height,
        ));
    }
    let filter_complex = filter_parts.join(";");

    // Build arguments.
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(input)
        .arg("-filter_complex")
        .arg(&filter_complex);

    // Map each scaled video output.
    for (i, _tier) in tiers.iter().enumerate() {
        cmd.arg("-map").arg(format!("[v{i}out]"));
        cmd.arg(format!("-c:v:{i}")).arg(video_encoder);
        cmd.arg(format!("-b:v:{i}"))
            .arg(format!("{}k", _tier.video_bitrate_kbps));
        // Keyframe interval: 2× segment duration for clean seeking.
        cmd.arg(format!("-g:{i}")).arg("48");
        cmd.arg(format!("-keyint_min:{i}")).arg("48");
        // Force closed GOPs so segments are independently decodable.
        cmd.arg(format!("-flags:{i}")).arg("+cgop");
    }

    // Map and encode audio once (single stream a:0 shared by all variants).
    // Each variant references this same audio stream via var_stream_map.
    cmd.arg("-map").arg("0:a:0");
    cmd.arg("-c:a").arg(audio_encoder);
    cmd.arg("-b:a").arg("128k");

    // HLS muxer settings.
    cmd.arg("-f").arg("hls");
    cmd.arg("-hls_time").arg("6");
    cmd.arg("-hls_list_size").arg("0"); // keep all segments in playlist
    cmd.arg("-hls_flags").arg("independent_segments");
    cmd.arg("-hls_segment_type").arg("mpegts"); // .ts segments

    // var_stream_map: one variant per video stream, all sharing audio stream 0.
    let var_stream_parts: Vec<String> = (0..tiers.len()).map(|i| format!("v:{i},a:0")).collect();
    cmd.arg("-var_stream_map").arg(var_stream_parts.join(" "));

    // Master playlist: written by ffmpeg as master.m3u8 in the output dir.
    // ffmpeg's auto-generated master playlist uses relative URLs.
    // Each variant playlist is written as {tier_name}/playlist.m3u8.
    cmd.arg("-master_pl_name").arg("master.m3u8");

    // Segment filename pattern: %v/segment_%03d.ts
    cmd.arg("-hls_segment_filename")
        .arg(format!("{}/%v/segment_%03d.ts", output_dir.display()));

    // Variant playlist paths: %v expands to the variant stream index label.
    // We use a pattern that puts each variant playlist in its tier subdir.
    cmd.arg(format!("{}/%v/playlist.m3u8", output_dir.display()));

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => HlsError::FfmpegNotFound,
        _ => HlsError::SpawnError(e.to_string()),
    })?;

    Ok(HlsTranscodeHandle {
        child,
        session_dir: output_dir.to_path_buf(),
    })
}

// ---------------------------------------------------------------------------
// Session directory management
// ---------------------------------------------------------------------------

/// Create a new session directory under `cache_dir` with a unique UUID name.
pub async fn create_session_dir(cache_dir: &Path) -> Result<PathBuf, HlsError> {
    let uuid = new_session_id();
    let dir = cache_dir.join(&uuid);
    tokio::fs::create_dir_all(&dir).await.map_err(|e| {
        HlsError::IoError(format!(
            "failed to create session dir {}: {e}",
            dir.display()
        ))
    })?;
    Ok(dir)
}

/// Generate a random UUID v4 session ID.
fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// True when `id` is a well-formed UUID — HLS session ids are UUID v4
/// (see [`new_session_id`]).
///
/// The serving route validates the URL `session_id` segment against this
/// before joining it into the cache dir: a non-UUID segment (e.g. `..`) must
/// never reach the filesystem, or the traversal guard could be sidestepped
/// by choosing the attacker's own parent as the session dir.
pub fn is_valid_session_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// Clean up session directories whose last access time is older than `ttl`.
///
/// Returns the number of directories removed.
pub async fn cleanup_expired(cache_dir: &Path, ttl: Duration) -> Result<u64, HlsError> {
    let now = SystemTime::now();
    let cutoff = now.checked_sub(ttl).unwrap_or(UNIX_EPOCH);

    let mut removed: u64 = 0;

    let mut entries = tokio::fs::read_dir(cache_dir).await.map_err(|e| {
        HlsError::IoError(format!(
            "failed to read cache dir {}: {e}",
            cache_dir.display()
        ))
    })?;

    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| HlsError::IoError(format!("failed to read dir entry: {e}")))?
    {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }

        let modified = match entry.metadata().await {
            Ok(m) => match m.modified() {
                Ok(t) => t,
                Err(_) => continue,
            },
            Err(_) => continue,
        };

        if modified < cutoff {
            if let Err(e) = tokio::fs::remove_dir_all(&path).await {
                tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "failed to clean up expired HLS session directory"
                );
            } else {
                removed += 1;
                tracing::debug!(
                    path = %path.display(),
                    "cleaned up expired HLS session"
                );
            }
        }
    }

    Ok(removed)
}

/// Touch a session directory (update its mtime) to signal activity.
///
/// Called on each segment/playlist request to keep the session alive.
/// `cleanup_expired` keys off the **directory's** mtime, so this updates the
/// directory itself rather than writing a marker file inside it.
///
/// Throttled: segment requests arrive every ~2–6 s per rendition, and the
/// m3u8/segment writes already refresh the dir mtime during active playback.
/// The stat-and-skip below turns the hottest serving path into a single stat
/// between refreshes.
pub async fn touch_session_dir(session_dir: &Path) -> Result<(), HlsError> {
    const TOUCH_INTERVAL: Duration = Duration::from_secs(15);
    if let Ok(meta) = tokio::fs::metadata(session_dir).await {
        if let Ok(modified) = meta.modified() {
            if let Ok(age) = modified.elapsed() {
                if age < TOUCH_INTERVAL {
                    return Ok(());
                }
            }
        }
    }
    // Update the directory's mtime in place — one open + utimensat, no
    // content write (the old marker-file write never changed the dir mtime
    // after its first creation, so it was doing nothing for cleanup).
    let now = SystemTime::now();
    let file = tokio::fs::File::open(session_dir).await.map_err(|e| {
        HlsError::IoError(format!(
            "failed to open session dir {} for touch: {e}",
            session_dir.display()
        ))
    })?;
    // `set_times` is a std-only API; `into_std` hands the open handle over
    // for a single utimensat call (sub-microsecond, no content write).
    file.into_std()
        .await
        .set_times(std::fs::FileTimes::new().set_modified(now))
        .map_err(|e| {
            HlsError::IoError(format!(
                "failed to touch session dir {}: {e}",
                session_dir.display()
            ))
        })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendition_ladder_has_three_tiers() {
        assert_eq!(RENDITION_LADDER.len(), 3);
    }

    #[test]
    fn active_tiers_caps_at_source_height() {
        // 720p source → only 720p and 480p tiers (no 1080p).
        let tiers = active_tiers(720);
        assert_eq!(tiers.len(), 2);
        assert_eq!(tiers[0].name, "720p");
        assert_eq!(tiers[1].name, "480p");
    }

    #[test]
    fn active_tiers_480p_source_gets_only_480p() {
        let tiers = active_tiers(480);
        assert_eq!(tiers.len(), 1);
        assert_eq!(tiers[0].name, "480p");
    }

    #[test]
    fn active_tiers_below_480p_returns_empty() {
        // Source is too low-res for any tier.
        let tiers = active_tiers(240);
        assert!(tiers.is_empty());
    }

    #[test]
    fn active_tiers_1080p_source_gets_all_three() {
        let tiers = active_tiers(1080);
        assert_eq!(tiers.len(), 3);
        assert_eq!(tiers[0].name, "1080p");
        assert_eq!(tiers[1].name, "720p");
        assert_eq!(tiers[2].name, "480p");
    }

    #[test]
    fn active_tiers_2160p_source_still_gets_all_three() {
        // 4K source — we don't have a 4K tier, so cap at 1080p.
        let tiers = active_tiers(2160);
        assert_eq!(tiers.len(), 3);
    }

    #[test]
    fn active_tiers_above_1080p_caps_correctly() {
        // A common case: 1440p monitor recording. Should still get 1080p.
        let tiers = active_tiers(1440);
        assert_eq!(tiers.len(), 3);
        assert_eq!(tiers[0].name, "1080p");
    }

    #[test]
    fn rendition_ladder_bandwidth_is_monotonic() {
        // Higher quality tiers must have higher bandwidth values
        // so clients can make correct adaptation decisions.
        for w in RENDITION_LADDER.windows(2) {
            assert!(
                w[0].bandwidth > w[1].bandwidth,
                "{} bandwidth {} should be > {} bandwidth {}",
                w[0].name,
                w[0].bandwidth,
                w[1].name,
                w[1].bandwidth,
            );
        }
    }

    #[tokio::test]
    async fn cleanup_removes_expired_dirs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("hls");

        // Create a session dir and set its mtime to 2 hours ago.
        let old_dir = cache.join("old-session");
        tokio::fs::create_dir_all(&old_dir).await.unwrap();

        // Set mtime to the past via filetime.
        let past = SystemTime::now()
            .checked_sub(Duration::from_secs(7200))
            .unwrap();
        filetime::set_file_mtime(&old_dir, past.into()).ok();

        // Create a fresh session dir (just created = now).
        let fresh_dir = cache.join("fresh-session");
        tokio::fs::create_dir_all(&fresh_dir).await.unwrap();

        // Cleanup with 1-hour TTL.
        let removed = cleanup_expired(&cache, Duration::from_secs(3600))
            .await
            .expect("cleanup should succeed");

        assert_eq!(removed, 1, "only the old session should be removed");
        assert!(
            !old_dir.try_exists().unwrap_or(false),
            "old session dir should be deleted"
        );
        assert!(
            fresh_dir.try_exists().unwrap_or(false),
            "fresh session dir should still exist"
        );
    }

    /// Integration test: start an HLS transcode with real ffmpeg and verify
    /// the expected output files are created. Skips if ffmpeg is not on PATH.
    #[tokio::test]
    async fn hls_transcode_produces_segments_and_master_playlist() {
        // Check if ffmpeg is available.
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);

        if !has_ffmpeg {
            eprintln!(
                "skipping hls_transcode_produces_segments_and_master_playlist: ffmpeg not found"
            );
            return;
        }

        // Create a short test video using ffmpeg (1 second, test pattern).
        let tmp = tempfile::tempdir().expect("tempdir");
        let input = tmp.path().join("test_input.mp4");
        let output_dir = tmp.path().join("hls_output");
        tokio::fs::create_dir_all(&output_dir).await.unwrap();

        // Generate a minimal test video (640x480, 2 seconds).
        let gen_status = tokio::process::Command::new("ffmpeg")
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=640x480:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
                "-t",
                "2",
                "-y",
            ])
            .arg(&input)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");

        if !gen_status.success() {
            eprintln!("skipping hls_transcode_produces_segments_and_master_playlist: failed to generate test input");
            return;
        }

        // Run HLS transcode with tiers capped at source height (480p source → 480p tier).
        let tiers = active_tiers(480);
        assert!(!tiers.is_empty(), "at least one tier should be active");

        let handle = start_hls_transcode(&input, &output_dir, &tiers, "libx264", "aac")
            .await
            .expect("HLS transcode should start");

        // Wait for ffmpeg to finish.
        let status = handle.wait().await.expect("ffmpeg should finish");
        assert!(status.success(), "ffmpeg should exit successfully");

        // Verify the master playlist exists.
        let master_pl = output_dir.join("master.m3u8");
        assert!(
            master_pl.exists(),
            "master playlist should exist at {}",
            master_pl.display()
        );

        let master_contents = tokio::fs::read_to_string(&master_pl)
            .await
            .expect("should read master playlist");
        assert!(
            master_contents.contains("#EXTM3U"),
            "master playlist should be valid M3U8"
        );
        assert!(
            master_contents.contains("#EXT-X-STREAM-INF"),
            "master playlist should reference variant streams"
        );

        // Verify variant playlists and segments exist.
        // ffmpeg's %v expands to the variant stream index (0, 1, 2, ...),
        // not the tier name. For a single-tier transcode, %v = "0".
        for (tier_idx, _tier) in tiers.iter().enumerate() {
            let vdir = output_dir.join(tier_idx.to_string());
            let variant_pl = vdir.join("playlist.m3u8");
            assert!(
                variant_pl.exists(),
                "variant playlist should exist at {}",
                variant_pl.display()
            );

            // At least one .ts segment should exist.
            let mut has_segments = false;
            let mut entries = tokio::fs::read_dir(&vdir).await.unwrap();
            while let Ok(Some(entry)) = entries.next_entry().await {
                if entry
                    .file_name()
                    .to_str()
                    .map(|n| n.ends_with(".ts"))
                    .unwrap_or(false)
                {
                    has_segments = true;
                    break;
                }
            }

            assert!(
                has_segments,
                "variant {} should have at least one .ts segment",
                tier_idx
            );
        }
    }
}
