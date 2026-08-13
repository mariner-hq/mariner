//! Probed technical/stream metadata model and repository.
//!
//! External modules import only the types re-exported here; the repository
//! functions are crate-internal (see the cfg'd re-exports below).

mod model;
// Repository functions are expected to be first consumed by the enrichment
// pipeline.
mod repo;

pub use model::*;

// Repo functions are crate-internal: re-exported `pub(crate)` in production
// builds and `pub` under the `test-utils` feature for cross-crate tests.
#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
// The allow covers functions not yet consumed by a service.
#[allow(unused_imports)]
pub(crate) use repo::*;

#[cfg(test)]
mod tests;
