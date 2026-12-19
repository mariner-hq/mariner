//! TvShow data model and repository; repo functions are re-exported here.

mod health;
mod model;
mod repo;

pub use model::*;

// Health-row types are part of the model surface (services and the api crate build
// their reports/DTOs from them).
pub use health::ShowHealthItem;
pub use model::EpisodeGapShow;
pub use repo::ShowMetadataGaps;

pub use health::*;
pub use repo::*;

#[cfg(test)]
mod tests;
