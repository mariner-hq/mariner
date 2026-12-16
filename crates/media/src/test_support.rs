#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Subprocess test fixtures for the media layer.

use std::path::{Path, PathBuf};

/// Write an executable fake-`ffprobe` shell script into `dir` that runs `body`
/// when invoked, letting tests exercise the full subprocess path without a real
/// ffprobe (which may not exist in CI). Linux-only, matching the project target.
pub fn write_fake_ffprobe(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    // Write to a private name, make it executable, then rename into place. The
    // rename is atomic, so the path handed to `exec` is never open for writing —
    // a just-written executable can otherwise race its own exec and fail with
    // ETXTBSY under load.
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

/// A minimal valid PGS (HDMV Presentation Graphic Stream) `.sup` sample:
/// a 320x240 canvas with a white 160x40 box at (80, 180) shown from 0.5 s to
/// 2.0 s. Built from the standard PCS/PDS/WDS/ODS/END segments so tests can
/// exercise the real bitmap overlay path without a checked-in binary fixture.
pub fn minimal_pgs_sup() -> Vec<u8> {
    fn segment(pts: u32, kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(13 + payload.len());
        out.extend_from_slice(b"PG");
        out.extend_from_slice(&pts.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes()); // DTS: only PTS is used for still subtitles
        out.push(kind);
        out.extend_from_slice(
            &u16::try_from(payload.len())
                .expect("segment fits u16")
                .to_be_bytes(),
        );
        out.extend_from_slice(payload);
        out
    }

    // PCS (0x16): 320x240, composition state epoch start, one object at (80, 180).
    let pcs: [u8; 19] = [
        0x01, 0x40, 0x00, 0xf0, // video width 320, height 240
        0x10, // frame rate code (25 Hz)
        0x00, 0x00, // composition number 0
        0x80, // epoch start
        0x00, // palette update off
        0x00, // palette id 0
        0x01, // one composition object
        0x00, 0x00, // object id 0
        0x00, // window id 0
        0x00, // no cropping
        0x00, 0x50, // x = 80
        0x00, 0xb4, // y = 180
    ];
    // PDS (0x14): transparent entry 0, opaque white (Y=235, Cb/Cr=128) entry 1.
    let pds: [u8; 12] = [
        0x00, 0x00, // palette id/version
        0x00, 0x00, 0x80, 0x80, 0x00, // entry 0: transparent
        0x01, 0xeb, 0x80, 0x80, 0xff, // entry 1: white opaque
    ];
    // WDS (0x17): one full-canvas window.
    let wds: [u8; 10] = [
        0x01, // one window
        0x00, // window id 0
        0x00, 0x00, // x
        0x00, 0x00, // y
        0x01, 0x40, // width 320
        0x00, 0xf0, // height 240
    ];
    // ODS (0x15): object 0, version 0, first+last fragment, 160x40 RLE bitmap.
    // Each row of the 160x40 white box is the validated 6-byte RLE run.
    let row = [0x00, 0xc0, 0xa0, 0x01, 0x00, 0x00];
    let mut rle = Vec::with_capacity(row.len() * 40);
    for _ in 0..40 {
        rle.extend_from_slice(&row);
    }
    let object_data_len = 4 + rle.len(); // width + height + RLE
    let mut ods = Vec::with_capacity(7 + object_data_len);
    ods.extend_from_slice(&[0x00, 0x00, 0x00, 0x80]);
    ods.extend_from_slice(&[
        ((object_data_len >> 16) & 0xff) as u8,
        ((object_data_len >> 8) & 0xff) as u8,
        (object_data_len & 0xff) as u8,
    ]);
    ods.extend_from_slice(&160u16.to_be_bytes());
    ods.extend_from_slice(&40u16.to_be_bytes());
    ods.extend_from_slice(&rle);

    // End of display set at PTS 2.0 s (composition number 1, zero objects).
    let end_set: [u8; 11] = [
        0x01, 0x40, 0x00, 0xf0, 0x10, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
    ];

    let mut sup = Vec::new();
    sup.extend_from_slice(&segment(45_000, 0x16, &pcs));
    sup.extend_from_slice(&segment(45_000, 0x14, &pds));
    sup.extend_from_slice(&segment(45_000, 0x17, &wds));
    sup.extend_from_slice(&segment(45_000, 0x15, &ods));
    sup.extend_from_slice(&segment(45_000, 0x80, &[]));
    sup.extend_from_slice(&segment(180_000, 0x16, &end_set));
    sup.extend_from_slice(&segment(180_000, 0x80, &[]));
    sup
}

/// Whether `ffmpeg` is on PATH and runnable.
pub async fn ffmpeg_available() -> bool {
    tokio::process::Command::new("ffmpeg")
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Generate a 320x240 black H.264 + AAC Matroska file with the minimal PGS
/// subtitle stream embedded at absolute stream index 2. Returns `None` when
/// ffmpeg is unavailable or the fixture cannot be generated (skips the test).
pub async fn generate_pgs_sample_video(dir: &Path) -> Option<PathBuf> {
    if !ffmpeg_available().await {
        eprintln!("skipping PGS fixture test: ffmpeg not found");
        return None;
    }
    let sup = dir.join("minimal_pgs.sup");
    std::fs::write(&sup, minimal_pgs_sup()).expect("write PGS sample");
    let output = dir.join("pgs_sample.mkv");
    let status = tokio::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x240:r=25:d=5",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=5",
            "-i",
        ])
        .arg(&sup)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-map",
            "2:s:0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-c:s",
            "copy",
            "-t",
            "5",
        ])
        .arg(&output)
        .status()
        .await
        .ok()?;
    if !status.success() {
        eprintln!("skipping PGS fixture test: ffmpeg fixture generation failed");
        return None;
    }
    Some(output)
}

/// Generate the same 5 s H.264 + AAC sample with the PGS subtitle stream
/// transcoded to an embedded `dvd_subtitle` stream (absolute stream index 2).
/// Exercises ffmpeg's dvdsub decoder through the bitmap overlay path.
pub async fn generate_dvd_sample_video(dir: &Path) -> Option<PathBuf> {
    let pgs = generate_pgs_sample_video(dir).await?;
    let output = dir.join("dvd_sample.mkv");
    let status = tokio::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&pgs)
        .args([
            "-map", "0:v:0", "-map", "0:a:0?", "-map", "0:s:0", "-c:v", "copy", "-c:a", "copy",
            "-c:s", "dvdsub",
        ])
        .arg(&output)
        .status()
        .await
        .ok()?;
    if !status.success() {
        eprintln!("skipping DVD subtitle fixture test: dvdsub encoding failed");
        return None;
    }
    Some(output)
}

/// Decode one RGB24 video frame at `at_seconds` from `input` via ffmpeg.
/// Returns `None` when ffmpeg is unavailable or the frame cannot be decoded.
pub async fn decode_frame_rgb24(input: &Path, at_seconds: f64) -> Option<Vec<u8>> {
    if !ffmpeg_available().await {
        return None;
    }
    let output = tokio::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(input)
        .args([
            "-ss",
            &format!("{at_seconds:.3}"),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .await
        .ok()?;
    (output.status.success() && !output.stdout.is_empty()).then_some(output.stdout)
}
