//! Playback resume state data model and repository (ADR-023 facade).
//!
//! One row per (user, media_item) pair — the "where did this user leave
//! off" record that streaming tasks (MAR-027 onward) write to. External
//! modules import only the types re-exported here; the repository functions
//! are crate-internal (see the cfg'd re-exports below).

mod model;
// Repository functions are consumed by the playback service (ADR-023).
mod repo;

pub use model::*;

// The repository layer is crate-internal (ADR-023): the API crate reaches it
// only through services. Functions are `pub` inside this private module and
// re-exported below at `pub(crate)` in production builds. Cross-crate tests
// (api/bench/mariner dev-dependencies) enable `test-utils` to re-open them
// (ADR-018).
#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
#[allow(unused_imports)]
pub(crate) use repo::*;

#[cfg(test)]
mod tests;
