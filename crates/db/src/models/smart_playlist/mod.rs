//! Smart playlist model and repository.
//!
//! A smart playlist is a saved query — a filtered subtree plus sort keys,
//! evaluated at read time against the current DB state and never materialized.

mod model;
mod repo;

pub use model::*;

#[cfg(not(feature = "test-utils"))]
pub use repo::*;
#[cfg(feature = "test-utils")]
pub use repo::*;

#[cfg(test)]
mod tests;
