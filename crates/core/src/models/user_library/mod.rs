//! User-library access model and repository.

mod model;
mod repo;

pub use model::*;

#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
#[allow(unused_imports)]
pub(crate) use repo::*;

#[cfg(test)]
mod tests;
