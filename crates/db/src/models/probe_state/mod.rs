//! Per-item probe verdict: state, error, attempt budget, and the source version
//! it applied to. Row absence means pending.

mod model;
mod repo;

pub use model::*;
pub use repo::*;

#[cfg(test)]
mod tests;
