//! Native subtitle handling — pure text conversion to WebVTT, with no network,
//! database or subprocess. Converts SRT and ASS/SSA and normalizes WebVTT; core
//! uses this for file-based text subtitles and falls back to ffmpeg for container
//! extraction and anything unsupported.
//!
//! ASS styling is not preserved: override tags (`{...}`) are stripped and `\N`
//! line breaks are honoured.

#![cfg_attr(test, allow(clippy::panic))]
pub mod convert;

pub use convert::{ConvertError, to_webvtt};
