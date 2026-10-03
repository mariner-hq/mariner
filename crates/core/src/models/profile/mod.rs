//! Profile data model and repository.

mod model;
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
