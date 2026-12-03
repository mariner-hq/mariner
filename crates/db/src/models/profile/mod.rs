//! Profile data model and repository.

mod model;
mod repo;

pub use model::*;

// Repo functions are pub in production and pub under `test-utils` for
// cross-crate tests.
pub use repo::*;

#[cfg(test)]
mod tests;
