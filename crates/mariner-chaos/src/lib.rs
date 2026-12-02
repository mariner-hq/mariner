//! R5 failure-injection / chaos harness for Mariner.
//!
//! This crate is a **scheduled or manual tool**, never a production
//! dependency and never a blocking pull-request gate. Every scenario is a
//! deterministic, in-process fault injection that needs no NAS, no real
//! FFmpeg binary, and no network:
//!
//! - the harness writes tiny `#!/bin/sh` stand-ins for `ffmpeg` into a
//!   temporary directory and injects them through the same runner seams the
//!   tests use (`FfmpegRunner::with_executable`,
//!   `FfmpegRemuxRunner::with_executable`);
//! - every process it signals is a child it spawned itself (tracked by pid),
//!   so nothing is ever killed by name;
//! - every scenario cleans up its tempdir and bounds its own resources
//!   (20 disconnects, a fixed write burst, fixed timeouts).
//!
//! Run everything with:
//!
//! ```text
//! cargo run -p mariner-chaos -- --scenario all
//! ```
//!
//! or through the assertion suite:
//!
//! ```text
//! bash scripts/chaos.sh
//! ```
//!
//! The documented R5 matrix and the scenarios that still need FUSE or real
//! hardware live in `docs/chaos.md`.

mod error;

pub mod fake_ffmpeg;
pub mod scenarios;
pub mod util;

pub use error::{ChaosError, ChaosResult};
