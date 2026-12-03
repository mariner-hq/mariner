//! Provider-returned trailer links; read-only here — all writes go through the
//! WriteActor's `insert_trailers`.

mod model;
mod repo;

pub use model::Trailer;

pub use repo::*;
