//! Artwork/image variant read model (ADR-068). Read-only: all writes go
//! through the WriteActor's `insert_images` (verify.sh grep guard).

mod model;
mod repo;

pub use model::{CachedImageRow, MediaImage};

// Repo functions are crate-internal (see the person module for the pattern).
#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
#[allow(unused_imports)]
pub(crate) use repo::*;
