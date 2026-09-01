//! Per-season marker-analysis freshness/status model (D-7).
//!
//! External modules import only the types re-exported here; the repository
//! functions are crate-internal (see the cfg'd re-exports below).

mod model;
mod repo;

pub use model::*;
// The status route's DTO references the row type; the query itself stays
// crate-internal and is reached through `MarkerAnalysisService`.
pub use repo::FailedAnalysisRow;

#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
#[allow(unused_imports)]
pub(crate) use repo::*;

#[cfg(test)]
mod tests;
