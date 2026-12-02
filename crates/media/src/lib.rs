//! Mariner media: the ffprobe/ffmpeg process layer.
//!
//! Probing, hardware-acceleration planning, HLS/transcode/remux/trickplay/
//! subtitle process control, and the audio-window PCM extraction used by
//! marker detection. Media may expose `tokio::process` handles in public
//! signatures; it returns plain data and never
//! touches the database, the event bus, or core's `AppState`.

#![cfg_attr(test, allow(clippy::panic))]
pub mod config;
pub mod hardware;
pub mod hls;
pub mod markers;
pub mod probe;
pub mod process;
pub mod remux;
pub mod subtitles;
pub mod transcode;
pub mod trickplay;
pub mod util;

#[cfg(any(test, feature = "test-utils"))]
pub mod test_support;

/// Serializes the tests that spawn probe/ffmpeg subprocesses across the
/// whole crate (a stub rewrite racing a concurrent exec surfaces as
/// `ETXTBSY`). Shared so probe and trickplay tests cannot interfere.
#[cfg(test)]
pub(crate) static SUBPROCESS_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
