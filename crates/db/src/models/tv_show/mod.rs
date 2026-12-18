//! TvShow data model and repository; repo functions are re-exported here.

mod model;
mod repo;

pub use model::*;

// Health-row types are part of the model surface (services and the api crate build
// their reports/DTOs from them).
pub use model::EpisodeGapShow;
pub use repo::{ShowHealthItem, ShowMetadataGaps};

pub use repo::*;

#[cfg(test)]
mod tests;
