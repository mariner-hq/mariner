//! User favorite (watchlist) data model and repository; external modules
//! import only what is re-exported here.

mod model;
mod repo;

pub use model::*;

// Repo functions are crate-internal; the `test-utils` feature exposes them to
// cross-crate tests.
pub use repo::*;

#[cfg(test)]
mod tests;
