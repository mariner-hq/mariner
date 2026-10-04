//! Profile data model and repository.

mod model;
mod repo;

pub use model::*;

// Repo functions are crate-internal: re-exported `pub` in production
// builds and `pub` under the `test-utils` feature for cross-crate tests.
pub use repo::*;

#[cfg(test)]
mod tests;
