//! Playback resume state data model and repository.
//!
//! One row per (user, media_item) pair — the "where did this user leave
//! off" record that streaming tasks write to. External modules import only
//! the types re-exported here; the repository functions are crate-internal
//! (see the cfg'd re-exports below).

mod model;
// Repository functions are consumed by the playback service.
mod repo;

pub use model::*;

// Repo functions are crate-internal: re-exported `pub(crate)` in production
// builds and `pub` under the `test-utils` feature for cross-crate tests.
#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
#[allow(unused_imports)]
pub(crate) use repo::*;

#[cfg(test)]
mod tests;
