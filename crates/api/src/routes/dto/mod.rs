//! Shared response DTOs for library and item endpoints.
//!
//! These are distinct from internal domain structs so that future schema
//! changes to the database or domain model don't become API-breaking changes.

mod catalog;
mod identity;
mod jobs;
mod media;
mod ops;
mod sessions;
mod social;
mod theme;

pub use catalog::*;
pub use identity::*;
pub use jobs::*;
pub use media::*;
pub use ops::*;
pub use sessions::*;
pub use social::*;
pub use theme::*;
