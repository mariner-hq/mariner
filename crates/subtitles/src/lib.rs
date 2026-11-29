//! Native subtitle handling — pure text conversion to WebVTT.
//!
//! No network, no database, no subprocess. Converts SubRip (SRT) and
//! SubStation Alpha (ASS/SSA) text to WebVTT, and normalizes WebVTT input.
//! `mariner-core` uses this first for file-based text subtitles and falls back
//! to ffmpeg (`mariner-media`) for container extraction and anything
//! unsupported.
//!
//! ASS styling is not preserved — the renderer only consumes plain cue text,
//! matching the existing lossy ffmpeg behavior. Override tags (`{...}`) are
//! stripped and `\N` line breaks are honored.

#![cfg_attr(test, allow(clippy::panic))]
pub mod convert;

pub use convert::{to_webvtt, ConvertError};
