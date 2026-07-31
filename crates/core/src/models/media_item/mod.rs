//! MediaItem data model and repository (ADR-023 facade).
//!
//! External modules import only the types re-exported here; the repository
//! functions are crate-internal (see the cfg'd re-exports below).

mod model;
// Some repository functions are not yet consumed by a service; the allow
// covers them in production builds (ADR-023).
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
mod repo;

pub use model::*;

// The repository layer is crate-internal (ADR-023): the API crate reaches it
// only through services. Functions are `pub` inside this private module and
// re-exported below at `pub(crate)` in production builds. Cross-crate tests
// (api/bench/mariner dev-dependencies) enable `test-utils` to re-open them
// (ADR-018). Some functions are not yet called by a service — that is
// expected; they exist for future write-capable services.
#[cfg(feature = "test-utils")]
pub use repo::*;
#[cfg(not(feature = "test-utils"))]
// Module-private until a service calls these functions (ADR-023);
// the allow covers modules whose fns are not yet consumed by a service.
#[allow(unused_imports)]
pub(crate) use repo::*;

// The tests live in this facade module and inherit types + repo fns via
// `use super::*`; the error/pool names below are referenced by the tests.

#[cfg(test)]
mod tests;
