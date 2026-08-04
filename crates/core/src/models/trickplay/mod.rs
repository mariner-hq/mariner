//! Trickplay scrubbing thumbnails model and repository (ADR-023 facade).
//!
//! External modules import only the types re-exported here; the repository
//! functions are crate-internal (see the cfg'd re-exports below).

mod model;
mod repo;

pub use model::*;

#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
pub(crate) use repo::*;

#[cfg(test)]
mod tests;
