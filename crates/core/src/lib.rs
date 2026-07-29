//! Mariner core: scanning, metadata, library domain model

pub mod config;
pub mod metadata;
pub mod models;
pub mod scanner;
pub mod util;

/// Shared test helpers — in-memory SQLite pool with migrations, `now_secs()`, etc.
///
/// Available to external crates during testing by depending on `mariner-core`
/// with the `test-utils` feature enabled (typically in `[dev-dependencies]`).
#[cfg(any(test, feature = "test-utils"))]
pub mod test_support;
