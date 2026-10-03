//! Trailer read model — provider-returned trailer/video links persisted by the
//! enrichment write path (ADR-067 no-waste). Read-only: all writes go through
//! the WriteActor's `insert_trailers`.

mod model;
mod repo;

pub use model::Trailer;

// Repo functions are crate-internal (see the person module for the pattern).
pub use repo::*;
