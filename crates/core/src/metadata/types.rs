//! Shared provider interchange types.
//!
//! The definitions live in `mariner-types` (they are persisted in JSON
//! blobs and shared across the provider, db, and core crates); this module
//! re-exports them for the metadata layer.

pub use mariner_types::providers::*;
