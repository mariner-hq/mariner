//! Per-season marker-analysis status; external modules import only the
//! re-exports, and the query functions stay crate-internal.

mod model;
mod repo;

pub use model::*;
// The status route's DTO references this row type; the query itself stays
// crate-internal and is reached through `MarkerAnalysisService`.
pub use repo::FailedAnalysisRow;

pub use repo::*;

#[cfg(test)]
mod tests;
