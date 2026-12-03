//! Failure-injection / chaos harness for Mariner.
//!
//! This crate is a **scheduled or manual tool**, never a production dependency
//! and never a blocking pull-request gate. Every scenario is deterministic,
//! in-process fault injection needing no NAS, real FFmpeg binary or network:
//!
//! - fake `#!/bin/sh` `ffmpeg` stand-ins are injected through the same runner
//!   seams the tests use (`FfmpegRunner::with_executable`,
//!   `FfmpegRemuxRunner::with_executable`);
//! - every process it signals is a child it spawned itself (tracked by pid), so
//!   nothing is ever killed by name;
//! - every scenario cleans up its tempdir and bounds its own resources.
//!
//! ```text
//! cargo run -p mariner-chaos -- --scenario all
//! bash scripts/chaos.sh
//! ```
//!
//! The scenario matrix and the cases that still need FUSE or real hardware live
//! in `docs/chaos.md`.

mod error;

pub mod fake_ffmpeg;
pub mod scenarios;
pub mod util;

pub use error::{ChaosError, ChaosResult};
