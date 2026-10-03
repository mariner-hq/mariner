//! Company data model and repository.
//!
//! External modules import only the types re-exported here; the repository
//! functions are crate-internal (see the cfg'd re-exports below).

mod model;
mod repo;

pub use model::*;

pub use repo::*;

#[cfg(test)]
mod tests;
