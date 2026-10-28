//! Shared response DTOs for library and item endpoints.
//!
//! These are distinct from internal domain structs so that future schema
//! changes to the database or domain model don't become API-breaking changes.

mod catalog;
mod identity;
mod media;
mod ops;
mod requests;
mod social;

pub use catalog::*;
pub use identity::*;
pub use media::*;
pub use ops::*;
pub use requests::*;
pub use social::*;
