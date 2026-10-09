//! Client device model and repository (MAR-096).

mod model;
mod repo;

pub use model::*;
pub use repo::*;

#[cfg(test)]
mod tests;
