#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Test facade — the single `test-utils` surface for dependent crates.
//!
//! Re-exports the db crate's seed factories and in-memory migrated pool
//!  plus the media subprocess fixtures, so `api` and the
//! binary keep a dev-dependency on `mariner-core` alone.

pub use mariner_db::test_support::*;
pub use mariner_media::test_support::write_fake_ffprobe;
