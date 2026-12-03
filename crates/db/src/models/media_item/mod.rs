//! MediaItem data model and repository; repo functions are re-exported here.

mod model;
mod repo;

pub use model::*;

// Duplicate-detection row types are part of the model surface (the api crate
// builds its DTOs from them).
pub use repo::{DuplicateGroup, DuplicateItem, HealthItem};

pub use repo::*;

#[cfg(test)]
mod tests;
