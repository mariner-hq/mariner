//! Generic scheduled-task model and repository (MAR-067).

mod model;
mod repo;

pub use model::*;
pub use repo::*;

#[cfg(test)]
mod tests;
