//! Generic scheduled-task model and repository.

mod model;
mod repo;

pub use model::*;
pub use repo::*;

#[cfg(test)]
mod tests;
