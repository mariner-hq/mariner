//! MediaItem data model and repository.
//!
//! External modules import only the types re-exported here; the repository
//! functions are crate-internal (see the cfg'd re-exports below).

mod model;
mod repo;

pub use model::*;

// Duplicate-detection row types are part of the model surface (the api crate
// builds its DTOs from them), so they re-export regardless of the feature.
pub use repo::{DuplicateGroup, DuplicateItem, HealthItem};

// Repo functions are crate-internal: re-exported `pub(crate)` in production
// builds and `pub` under the `test-utils` feature for cross-crate tests.
#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
// The allow covers functions not yet consumed by a service.
#[allow(unused_imports)]
pub(crate) use repo::*;

// Tests inherit types and repo functions via `use super::*`.

#[cfg(test)]
mod tests;
