//! Probed technical/stream metadata model and repository.
//!
//! External modules import only the types re-exported here; the repository
//! functions are crate-internal (see the cfg'd re-exports below).

mod model;
// Repository functions are expected to be first consumed by the enrichment
// pipeline.
mod repo;

pub use model::*;

// Repo functions are crate-internal: re-exported `pub` in production
// builds and `pub` under the `test-utils` feature for cross-crate tests.
pub use repo::*;

#[cfg(test)]
mod tests;
