//! TvShow data model and repository.
//!
//! External modules import only the types re-exported here; the repository
//! functions are crate-internal (see the cfg'd re-exports below).

mod model;
mod repo;

pub use model::*;

// Health-row types are part of the model surface (services and the api crate
// build their reports/DTOs from them), so they re-export regardless of the
// feature.
pub use repo::{ShowHealthItem, ShowMetadataGaps};

// Repo functions are crate-internal: re-exported `pub` in production
// builds and `pub` under the `test-utils` feature for cross-crate tests.
pub use repo::*;

#[cfg(test)]
mod tests;
