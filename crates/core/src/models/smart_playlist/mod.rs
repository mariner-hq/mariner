//! Smart playlist model and repository (MAR-026).
//!
//! A smart playlist is a saved query: a flat AND-combined list of
//! `{field, operator, value}` rules evaluated at read time against the
//! current DB state — never materialized. ADR-023 structure: types only in
//! [`model`], repository in [`repo`].

mod model;
mod repo;

pub use model::*;

#[cfg(not(feature = "test-utils"))]
pub(crate) use repo::*;
#[cfg(feature = "test-utils")]
pub use repo::*;

#[cfg(test)]
mod tests;
