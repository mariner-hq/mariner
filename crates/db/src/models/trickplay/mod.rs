//! Trickplay scrubbing thumbnails: model and repository. External modules import
//! only the re-exports; the query functions are crate-internal.

mod model;
mod repo;

pub use model::*;

#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
pub use repo::*;

#[cfg(test)]
mod tests;
